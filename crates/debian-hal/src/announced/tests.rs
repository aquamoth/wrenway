use super::*;

const TV: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 20);
const LAPTOP: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 21);

/// Labels as a name on the wire.
fn wire(labels: &[&str]) -> Vec<u8> {
    let labels = labels.iter().flat_map(|l| [&[l.len() as u8][..], l.as_bytes()].concat());
    labels.chain([0]).collect()
}

fn record(name: &[u8], kind: u16, ttl: u32, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len()).unwrap();
    [name, &kind.to_be_bytes(), &[0x80, 1], &ttl.to_be_bytes(), &length.to_be_bytes(), data].concat()
}

/// A response with these records.
fn response(records: &[Vec<u8>]) -> Vec<u8> {
    let count = u16::try_from(records.len()).unwrap().to_be_bytes();
    [&[0, 0, 0x84, 0, 0, 0][..], &count, &[0, 0, 0, 0], &records.concat()].concat()
}

/// What a device at `at` sends that has the service `label` of type `kind`, with these texts.
fn service(label: &str, kind: &str, texts: &[&str], at: Ipv4Addr) -> Vec<u8> {
    let (kind, host) = (wire(&[kind, "_tcp", "local"]), wire(&["host-1", "local"]));
    let name = [&[label.len() as u8][..], label.as_bytes(), &kind].concat();
    let text: Vec<u8> = texts.iter().flat_map(|t| [&[t.len() as u8][..], t.as_bytes()].concat()).collect();
    response(&[
        record(&kind, PTR, 4500, &name),
        record(&name, SRV, 120, &[&[0, 0, 0, 0, 0x1f, 0x49][..], &host].concat()),
        record(&name, TXT, 4500, &text),
        record(&host, A, 120, &at.octets()),
    ])
}

/// The names a file tells.
fn names(file: &str) -> Vec<(Ipv4Addr, String)> {
    read(file).into_iter().map(|(at, (name, _))| (at, name)).collect()
}

/// The names told after `messages`, each with who sent it.
fn told(messages: &[(Vec<u8>, Ipv4Addr)]) -> Vec<(Ipv4Addr, String)> {
    let (mut heard, now) = (Announcements::default(), Instant::now());
    messages.iter().for_each(|(message, from)| heard.hear(message, *from, now));
    names(&heard.file(now))
}

fn named(at: Ipv4Addr, name: &str) -> Vec<(Ipv4Addr, String)> {
    vec![(at, name.to_string())]
}

#[test]
fn a_device_is_named_by_the_service_that_carries_its_name() {
    let of = |label: &str, kind: &str, texts: &[&str]| told(&[(service(label, kind, texts, TV), TV)]);

    let cast = ["id=0a1b", "md=Smart TV", "fn=Living Room", "ca=4101"];
    assert_eq!(of("Smart-TV-0a1b", "_googlecast", &cast), named(TV, "Living Room"));
    assert_eq!(of("Kök", "_AirPlay", &["model=Example1,1"]), named(TV, "Kök"));
    assert_eq!(of("Example Laser 100", "_ipp", &["ty=Example Laser 100"]), named(TV, "Example Laser 100"));
}

#[test]
fn a_service_whose_name_isnt_its_devices_names_nothing() {
    let of = |label: &str, kind: &str, texts: &[&str]| told(&[(service(label, kind, texts, TV), TV)]);

    assert_eq!(of("0123456789ABCDEF", "_matter", &[]), [], "a number");
    assert_eq!(of("Example Laser @ office-pc", "_ipp", &[]), [], "a printer a computer shares");
    assert_eq!(of("Group-0a1b", "_googlecast", &["fn=Downstairs", "ca=2084"]), [], "a group of speakers");
    assert_eq!(of("Smart-TV-0a1b", "_googlecast", &["md=Smart TV"]), [], "it gives no name");
}

#[test]
fn a_device_names_itself_alone() {
    let laptops = service("Laptop", "_airplay", &[], LAPTOP);

    assert_eq!(told(&[(laptops.clone(), TV)]), [], "the TV answers for a laptop asleep");
    assert_eq!(told(&[(laptops, LAPTOP)]), named(LAPTOP, "Laptop"));
}

#[test]
fn a_question_and_a_message_cut_short_name_nothing() {
    let whole = service("Kitchen", "_airplay", &[], TV);
    let mut asked = whole.clone();
    asked[2] = 0;

    assert_eq!(told(&[(asked, TV)]), []);
    for length in 0..whole.len() {
        assert_eq!(told(&[(whole[..length].to_vec(), TV)]), [], "{length} bytes");
    }
}

#[test]
fn a_name_is_one_line_of_what_is_printed_and_no_longer_than_a_devices() {
    let of = |name: &str| told(&[(service("x", "_googlecast", &[&format!("fn={name}")], TV), TV)]);

    assert_eq!(of("  Living\n192.0.2.1 Room\t\u{202e}\u{200b} "), named(TV, "Living 192.0.2.1 Room"));
    assert_eq!(of("\u{7}\u{200b} "), []);
    assert_eq!(of(&"å".repeat(100)), named(TV, &"å".repeat(64)));
}

#[test]
fn of_several_services_the_first_kind_counts_and_of_several_printers_the_first_heard() {
    let cast = service("TV-1", "_googlecast", &["fn=Living Room"], TV);
    let (airplay, tray) = (service("TV", "_airplay", &[], TV), |n: &str| service(n, "_ipp", &[], TV));

    assert_eq!(told(&[(airplay, TV), (cast, TV)]), named(TV, "Living Room"));
    assert_eq!(told(&[(tray("Photos"), TV), (tray("Letters"), TV)]), named(TV, "Photos"));
}

#[test]
fn a_renamed_device_is_told_by_its_new_name_once_the_old_one_has_stood_a_minute() {
    let (mut heard, start) = (Announcements::default(), Instant::now());
    let later = |seconds: u64| start + Duration::from_secs(seconds);
    let name = [&[4][..], b"Hall", &wire(&["_airplay", "_tcp", "local"])].concat();
    let goodbye = response(&[record(&wire(&["_airplay", "_tcp", "local"]), PTR, 0, &name)]);

    heard.hear(&service("Hall", "_airplay", &[], TV), TV, start);
    assert_eq!(names(&heard.file(start)), named(TV, "Hall"));
    heard.hear(&service("Attic", "_airplay", &[], TV), TV, later(1));
    assert_eq!(names(&heard.file(later(100))), named(TV, "Hall"), "both there: the first stays");
    heard.hear(&goodbye, TV, later(101));
    heard.hear(&service("Attic", "_airplay", &[], TV), TV, later(102));
    assert_eq!(names(&heard.file(later(102))), named(TV, "Attic"));
    heard.hear(&service("x", "_googlecast", &["fn=Loft"], TV), TV, later(103));
    assert_eq!(names(&heard.file(later(161))), named(TV, "Attic"), "not twice in a minute");
    assert_eq!(names(&heard.file(later(162))), named(TV, "Loft"));
    assert_eq!(names(&heard.file(later(103 + 75 * 60))), [], "forgotten once its records are");
}

#[test]
fn a_flood_is_read_no_further_than_the_most_a_second_and_the_most_devices() {
    let (mut heard, start) = (Announcements::default(), Instant::now());
    let at = |n: u32| Ipv4Addr::from(u32::from(Ipv4Addr::new(10, 0, 0, 0)) + n);
    let hears = |heard: &mut Announcements, n: u32, now| heard.hear(&service("x", "_airplay", &[], at(n)), at(n), now);

    (0..1000).for_each(|n| hears(&mut heard, n, start));
    assert_eq!(names(&heard.file(start)).len(), MOST_A_SECOND as usize);
    (0..1000).for_each(|n| hears(&mut heard, n, start + Duration::from_secs(1 + u64::from(n / 100))));
    assert_eq!(names(&heard.file(start + Duration::from_secs(20))).len(), MOST_DEVICES);
}

#[test]
fn a_name_is_the_device_s_that_had_the_address_when_it_was_announced() {
    let mut names = Named::default();
    let tv = |at: Ipv4Addr| (at == TV).then(|| "02:00:00:00:00:01".to_string());
    let phone = |at: Ipv4Addr| (at == TV).then(|| "02:00:00:00:00:02".to_string());
    let a_tv = |at: Ipv4Addr, name: &str| vec![(at, (name.to_string(), Some(AnnouncedKind::Tv)))];
    let is = |hardware_address: &str, name: &str| Announced {
        hardware_address: hardware_address.into(),
        name: name.into(),
        kind: Some(AnnouncedKind::Tv),
    };

    assert_eq!(names.new_in(vec![], tv), []);
    assert_eq!(names.new_in(a_tv(TV, "Living Room"), |_| None), [], "nobody has the address yet");
    assert_eq!(names.new_in(a_tv(TV, "Living Room"), tv), [is("02:00:00:00:00:01", "Living Room")]);
    assert_eq!(names.new_in(a_tv(TV, "Living Room"), phone), [], "the phone has the TV's old address");
    assert_eq!(names.new_in(a_tv(TV, "Phone"), phone), [is("02:00:00:00:00:02", "Phone")]);

    let mut after_a_restart = Named::default();
    assert_eq!(after_a_restart.new_in(a_tv(TV, "Living Room"), phone), [], "of unknown age");
    assert_eq!(after_a_restart.new_in(a_tv(TV, "Phone"), phone), [is("02:00:00:00:00:02", "Phone")]);
}

#[test]
fn a_line_that_isnt_one_is_left_out() {
    let file = "nonsense\n192.168.42.20\n192.168.42.20 tv \n192.168.42.20 boat Hall\n192.168.42.20 Hall\n192.168.42.20 - Hall\n";
    assert_eq!(read(file), [(TV, ("Hall".to_string(), None))]);
}

#[test]
fn a_device_is_what_its_services_say_and_nothing_where_they_dont() {
    let of = |services: &[(&str, &[&str])]| {
        let (mut heard, now) = (Announcements::default(), Instant::now());
        services.iter().for_each(|(kind, texts)| heard.hear(&service("x", kind, texts, TV), TV, now));
        read(&heard.file(now)).pop().and_then(|(_, (_, device))| device)
    };
    let cast = |can: &str, model: &str| of(&[("_googlecast", &["fn=x", &format!("ca={can}"), &format!("md={model}")])]);

    assert_eq!(of(&[("_ipps", &[])]), Some(AnnouncedKind::Printer));
    assert_eq!(cast("4101", "Example TV"), Some(AnnouncedKind::Tv), "video and sound");
    assert_eq!(cast("199172", "Example speaker"), Some(AnnouncedKind::Speaker), "sound alone");
    assert_eq!(cast("231941", "Google Nest Hub"), None, "a smart display");
    assert_eq!(of(&[("_googlecast", &["fn=x"])]), None);
    assert_eq!(of(&[("_airplay", &["model=AppleTV14,1"])]), Some(AnnouncedKind::Tv));
    assert_eq!(of(&[("_airplay", &["model=AudioAccessory5,1"])]), Some(AnnouncedKind::Speaker));
    assert_eq!(of(&[("_airplay", &["model=MacBookPro18,1"])]), None, "a computer");
    assert_eq!(
        of(&[("_airplay", &["model=Example"]), ("_ipp", &[])]),
        Some(AnnouncedKind::Printer),
        "the first to tell"
    );
}

#[test]
fn what_a_device_is_is_told_at_once_though_its_name_was_told_just_before() {
    let (mut heard, now) = (Announcements::default(), Instant::now());

    heard.hear(&service("Hall", "_airplay", &[], TV), TV, now);
    assert_eq!(heard.file(now), "192.168.42.20 - Hall\n");
    heard.hear(&service("Example Laser", "_ipp", &[], TV), TV, now);
    assert_eq!(heard.file(now), "192.168.42.20 printer Hall\n");
}
