use super::*;

/// The LAN untagged, where every group's subnet is, and the group VLAN of Home and of Things.
const LAN: u32 = 1;
const HOME_VLAN: u32 = 10;
const THINGS_VLAN: u32 = 20;

const HOME: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 1);
const THINGS: Ipv4Addr = Ipv4Addr::new(192, 168, 43, 1);
const VISITORS: Ipv4Addr = Ipv4Addr::new(192, 168, 44, 1);

const A: u16 = 1;
const IN: u16 = 1;

fn group(id: &str, address: Ipv4Addr, reaches: &[&str]) -> Group {
    Group {
        id: id.into(),
        held: Held { address, prefix: 24 },
        reaches: reaches.iter().map(|r| r.to_string()).collect(),
    }
}

/// Home may connect to Things and itself, Things to itself, Visitors to nobody.
fn discovery() -> Discovery {
    let mut discovery = Discovery::default();
    discovery.set_groups(vec![
        group("home", HOME, &["home", "things"]),
        group("things", THINGS, &["things"]),
        group("visitors", VISITORS, &[]),
    ]);
    discovery
}

fn held() -> Vec<(u32, Vec<Held>)> {
    let at = |address| Held { address, prefix: 24 };
    let lan = at(Ipv4Addr::new(192, 168, 37, 1));
    vec![
        (LAN, vec![lan, at(HOME), at(THINGS), at(VISITORS)]),
        (HOME_VLAN, vec![at(HOME)]),
        (THINGS_VLAN, vec![at(THINGS)]),
    ]
}

/// A device in the subnet of the box's `address`, asking from `port`.
fn device(address: Ipv4Addr, port: u16) -> SocketAddrV4 {
    let [a, b, c, _] = address.octets();
    SocketAddrV4::new(Ipv4Addr::new(a, b, c, 20), port)
}

struct Net {
    discovery: Discovery,
    now: Instant,
}

impl Net {
    fn new() -> Self {
        Net { discovery: discovery(), now: Instant::now() }
    }

    fn later(&mut self, by: Duration) {
        self.now += by;
    }

    fn hears(
        &mut self,
        protocol: Protocol,
        from: SocketAddrV4,
        on: u32,
        to_everyone: bool,
        message: &[u8],
    ) -> Vec<Passed> {
        let received = Received { protocol, message, from, interface: on, to_everyone };
        self.discovery.pass(received, &held(), self.now)
    }

    fn mdns(&mut self, from: Ipv4Addr, on: u32, message: &[u8]) -> Vec<Passed> {
        self.hears(Protocol::Mdns, device(from, 5353), on, true, message)
    }

    fn ssdp(&mut self, from: SocketAddrV4, on: u32, message: &str) -> Vec<Passed> {
        self.hears(Protocol::Ssdp, from, on, true, message.as_bytes())
    }
}

/// The networks `passed` goes to, by the interface and the box's address there, all to everyone.
fn networks(passed: &[Passed]) -> Vec<(u32, Ipv4Addr)> {
    assert!(passed.iter().all(|p| p.to == p.protocol.group()), "to everyone: {passed:?}");
    passed.iter().map(|p| (p.interface, p.from)).collect()
}

fn name(labels: &[&str]) -> Vec<u8> {
    let mut name: Vec<u8> = labels.iter().flat_map(|l| [&[l.len() as u8], l.as_bytes()].concat()).collect();
    name.push(0);
    name
}

fn record(name: &[u8], kind: u16, ttl: u32, data: &[u8]) -> Vec<u8> {
    [name, &kind.to_be_bytes(), &0x8001u16.to_be_bytes(), &ttl.to_be_bytes(), &(data.len() as u16).to_be_bytes(), data]
        .concat()
}

/// A message with the flags `flags`, its questions (each with `class`), and its records by section.
fn message(flags: u16, questions: &[(&[u8], u16, u16)], sections: [&[Vec<u8>]; 3]) -> Vec<u8> {
    let mut message = [[0x12, 0x34], flags.to_be_bytes(), (questions.len() as u16).to_be_bytes()].concat();
    sections.iter().for_each(|s| message.extend((s.len() as u16).to_be_bytes()));
    for (name, kind, class) in questions {
        message.extend([name, &kind.to_be_bytes()[..], &class.to_be_bytes()[..]].concat());
    }
    sections.iter().for_each(|s| message.extend(s.concat()));
    message
}

fn asks(name: &[u8], kind: u16) -> Vec<u8> {
    message(0, &[(name, kind, IN)], [&[], &[], &[]])
}

fn printers() -> Vec<u8> {
    name(&["_ipp", "_tcp", "local"])
}

fn the_printer() -> Vec<u8> {
    name(&["Office v1.5", "_ipp", "_tcp", "local"])
}

/// The printer's answer to a search for printers: its service, and where it is.
fn printer_answers() -> Vec<u8> {
    let host = name(&["printer", "local"]);
    let service = [&[0, 0, 0, 0, 2, 119][..], &host].concat();
    message(
        0x8400,
        &[],
        [
            &[record(&printers(), PTR, 4500, &the_printer())],
            &[],
            &[record(&the_printer(), SRV, 120, &service), record(&host, A, 120, &[192, 168, 43, 20])],
        ],
    )
}

#[test]
fn a_search_goes_to_the_groups_the_asker_may_connect_to_and_its_own_other_network() {
    let mut net = Net::new();

    let from_home = net.mdns(HOME, HOME_VLAN, &asks(&printers(), PTR));

    assert_eq!(networks(&from_home), [(LAN, HOME), (LAN, THINGS), (THINGS_VLAN, THINGS)]);
    net.later(ONCE_WITHIN);
    assert_eq!(networks(&net.mdns(THINGS, LAN, &asks(&printers(), PTR))), [(THINGS_VLAN, THINGS)], "itself alone");
    assert_eq!(net.mdns(VISITORS, LAN, &asks(&printers(), PTR)), [], "Visitors don't find even each other");
    assert_eq!(net.mdns(Ipv4Addr::new(192, 168, 37, 1), LAN, &asks(&printers(), PTR)), [], "of no group");
}

#[test]
fn an_answer_and_an_announcement_go_to_the_groups_that_may_connect_to_the_device_as_they_are() {
    let mut net = Net::new();

    let passed = net.mdns(THINGS, LAN, &printer_answers());

    assert_eq!(networks(&passed), [(LAN, HOME), (HOME_VLAN, HOME), (THINGS_VLAN, THINGS)]);
    assert!(passed.iter().all(|p| p.message == printer_answers()));
    net.later(Duration::from_secs(1));
    let homes = message(0x8400, &[], [&[record(&name(&["laptop", "local"]), A, 120, &[192, 168, 42, 20])], &[], &[]]);
    assert_eq!(networks(&net.mdns(HOME, LAN, &homes)), [(HOME_VLAN, HOME)], "Things hears nothing of Home");
    let forged = net.hears(Protocol::Mdns, device(THINGS, 40000), LAN, true, &printer_answers());
    assert_eq!(forged, [], "an answer comes from mDNS's port");
}

#[test]
fn of_a_search_only_its_questions_go_on_and_a_probe_not_at_all() {
    let mut net = Net::new();
    let laptop = record(&name(&["laptop", "local"]), A, 120, &[192, 168, 42, 20]);
    let known = record(&printers(), PTR, 4500, &name(&["At home", "_ipp", "_tcp", "local"]));

    let search = message(0, &[(&printers(), PTR, IN | TOP_BIT)], [&[known], &[], std::slice::from_ref(&laptop)]);
    let passed = net.mdns(HOME, LAN, &search);

    let bare = [&[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0][..], &printers(), &[0, 12, 0x80, 1]].concat();
    assert!(passed.len() == 3 && passed.iter().all(|p| p.message == bare), "{passed:?}");
    let probe = message(0, &[(&name(&["laptop", "local"]), ANY, IN)], [&[], &[laptop], &[]]);
    assert_eq!(net.mdns(HOME, LAN, &probe), []);
}

#[test]
fn a_name_is_asked_for_where_it_was_heard_and_one_heard_nowhere_everywhere_the_asker_may_connect() {
    let mut net = Net::new();
    let laptop = name(&["laptop", "local"]);
    let everywhere = [(LAN, HOME), (LAN, THINGS), (THINGS_VLAN, THINGS)];
    assert_eq!(networks(&net.mdns(HOME, HOME_VLAN, &asks(&laptop, A))), everywhere, "heard nowhere yet");

    net.mdns(HOME, LAN, &message(0x8400, &[], [&[record(&laptop, A, 120, &[192, 168, 42, 20])], &[], &[]]));
    net.mdns(THINGS, LAN, &printer_answers());
    net.later(Duration::from_secs(1));

    let shouted = name(&["LAPTOP", "local"]);
    assert_eq!(networks(&net.mdns(HOME, HOME_VLAN, &asks(&shouted, A))), [(LAN, HOME)], "Things isn't told of it");
    let things = [(LAN, THINGS), (THINGS_VLAN, THINGS)];
    assert_eq!(networks(&net.mdns(HOME, HOME_VLAN, &asks(&the_printer(), SRV))), things);
    assert_eq!(networks(&net.mdns(HOME, HOME_VLAN, &asks(&name(&["printer", "local"]), A))), things);

    net.mdns(HOME, LAN, &message(0x8400, &[], [&[record(&laptop, A, 0, &[192, 168, 42, 20])], &[], &[]]));
    net.later(Duration::from_secs(1));
    let again = net.mdns(HOME, HOME_VLAN, &asks(&laptop, A));
    assert_eq!(networks(&again), [(LAN, HOME)], "a goodbye is one record's, not the name's");
    net.later(NAME_KEPT);
    assert_eq!(networks(&net.mdns(HOME, HOME_VLAN, &asks(&laptop, A))), everywhere, "not heard for long");

    // A service of Home's, by an odd name, tells its device's name too.
    let odd = name(&["_odd", "_ipp", "_tcp", "local"]);
    let service = [&[0, 0, 0, 0, 2, 119][..], &name(&["desk", "local"])].concat();
    net.mdns(HOME, LAN, &message(0x8400, &[], [&[record(&odd, SRV, 120, &service)], &[], &[]]));
    for (name, kind) in [(odd, SRV), (name(&["desk", "local"]), A)] {
        assert_eq!(networks(&net.mdns(HOME, HOME_VLAN, &asks(&name, kind))), [(LAN, HOME)]);
    }

    net.mdns(VISITORS, LAN, &message(0x8400, &[], [&[record(&laptop, A, 120, &[192, 168, 44, 20])], &[], &[]]));
    net.later(Duration::from_secs(1));
    assert_eq!(networks(&net.mdns(HOME, HOME_VLAN, &asks(&laptop, A))), everywhere, "Visitors' names hide no other");
}

#[test]
fn a_reverse_name_goes_to_its_own_subnet_and_the_boxs_own_names_nowhere() {
    let mut net = Net::new();
    let reverse = |labels: [&str; 4]| {
        [name(&labels)[..labels.iter().map(|l| l.len() + 1).sum()].to_vec(), name(&["in-addr", "arpa"])].concat()
    };

    let printers = net.mdns(HOME, HOME_VLAN, &asks(&reverse(["20", "43", "168", "192"]), PTR));
    assert_eq!(networks(&printers), [(LAN, THINGS), (THINGS_VLAN, THINGS)]);
    let laptops = net.mdns(HOME, HOME_VLAN, &asks(&reverse(["20", "42", "168", "192"]), PTR));
    assert_eq!(networks(&laptops), [(LAN, HOME)]);
    assert_eq!(net.mdns(HOME, HOME_VLAN, &asks(&reverse(["1", "43", "168", "192"]), PTR)), []);
    assert_eq!(net.mdns(HOME, HOME_VLAN, &asks(&name(&["router", "local"]), A)), []);
    assert_eq!(net.mdns(HOME, HOME_VLAN, &asks(&name(&["Wrenway", "_https", "_tcp", "local"]), SRV)), []);
}

#[test]
fn a_one_shot_querier_gets_the_answer_at_its_port_with_its_id_and_question_for_three_seconds() {
    let mut net = Net::new();
    let asker = device(HOME, 40000);
    let host = name(&["printer", "local"]);
    let asked = net.hears(Protocol::Mdns, asker, LAN, true, &asks(&host, A));
    let direct = asked.iter().all(|p| p.message.ends_with(&[0, 1, 0x80, 1]));
    assert!(asked.len() == 3 && direct, "for a direct answer: {asked:?}");
    let answer = message(0x8400, &[], [&[record(&host, A, 120, &[192, 168, 43, 20])], &[], &[]]);

    let passed = net.mdns(THINGS, LAN, &answer);

    let to_it: Vec<&Passed> = passed.iter().filter(|p| p.to == asker).collect();
    assert_eq!(to_it.len(), 1);
    assert_eq!((to_it[0].interface, to_it[0].from), (LAN, HOME));
    let read = Message::read(&to_it[0].message).unwrap();
    assert_eq!((read.id, read.questions.len()), (0x1234, 1));
    let expected = Record { name: host.clone(), kind: A, class: IN, ttl: 10, data: vec![192, 168, 43, 20] };
    assert_eq!(read.answers, [expected]);

    let visitors = message(0x8400, &[], [&[record(&host, A, 120, &[192, 168, 44, 20])], &[], &[]]);
    assert_eq!(net.mdns(VISITORS, LAN, &visitors), [], "Home may not connect to that one");
    net.later(ONE_SHOT_WAITS);
    assert!(net.mdns(THINGS, LAN, &answer).iter().all(|p| p.to != asker), "it no longer waits");
}

#[test]
fn a_compressed_name_in_a_records_data_is_read_whole() {
    // `_ipp._tcp.local` at 12, and an answer whose data is `Office` and a pointer to it.
    let mut answer = message(0x8400, &[(&printers(), PTR, IN)], [&[], &[], &[]]);
    answer[7] = 1;
    answer.extend([0xc0, 12, 0, 12, 0, 1, 0, 0, 0, 120, 0, 9, 6]);
    answer.extend(b"Office");
    answer.extend([0xc0, 12]);

    let read = Message::read(&answer).unwrap();

    assert_eq!(read.answers[0].data, name(&["Office", "_ipp", "_tcp", "local"]));
    assert_eq!(Message::read(&answer[..answer.len() - 1]), None, "cut short");
    let looped = [&message(0, &[], [&[], &[], &[]])[..4], &[0, 1, 0, 0, 0, 0, 0, 0, 0xc0, 12, 0, 1, 0, 1]].concat();
    assert_eq!(Message::read(&looped), None, "a pointer to itself");
}

#[test]
fn the_same_message_goes_to_the_same_place_once_so_another_relay_makes_no_loop() {
    let mut net = Net::new();
    let search = asks(&printers(), PTR);

    assert_eq!(net.mdns(HOME, HOME_VLAN, &search).len(), 3);
    net.later(ONCE_WITHIN / 2);
    assert_eq!(net.mdns(HOME, HOME_VLAN, &search), []);
    net.later(ONCE_WITHIN / 2);
    assert_eq!(net.mdns(HOME, HOME_VLAN, &search).len(), 3, "a repeat holds the next one back no longer");
    assert_eq!(net.hears(Protocol::Mdns, SocketAddrV4::new(HOME, 5353), LAN, true, &search), [], "the box's own");
}

#[test]
fn a_groups_devices_have_only_so_many_messages_a_second_passed_on() {
    let mut net = Net::new();
    let search = |i: u32| asks(&name(&[&format!("host-{i}"), "local"]), A);

    let passed = (0..1000).filter(|i| !net.mdns(HOME, HOME_VLAN, &search(*i)).is_empty()).count();

    assert_eq!(passed, MOST_A_SECOND as usize);
    assert!(!net.mdns(THINGS, LAN, &search(5000)).is_empty(), "another group isn't held back by it");
    net.later(Duration::from_secs(1));
    assert!(!net.mdns(HOME, HOME_VLAN, &search(1001)).is_empty());
}

#[test]
fn a_flood_of_searches_from_one_group_takes_no_answer_from_another() {
    let mut net = Net::new();
    for port in 0..150 {
        net.ssdp(device(VISITORS, 40000 + port), LAN, SEARCH);
    }
    let phone = device(HOME, 50000);
    net.ssdp(phone, LAN, SEARCH);

    let answer = net.hears(Protocol::Ssdp, device(THINGS, 1900), LAN, false, TV.as_bytes());

    assert_eq!(answer.iter().map(|p| p.to).collect::<Vec<_>>(), [phone]);
    assert_eq!(net.discovery.askers.len(), MOST_ASKERS + 1);
    let mut packed = message(0, &[(&[&[63][..], &[b'a'; 63], &[0]].concat(), A, IN)], [&[], &[], &[]]);
    packed.extend([0xc0, 12, 0, 1, 0, 1].repeat(1400));
    packed[4..6].copy_from_slice(&1401u16.to_be_bytes());
    assert_eq!(net.mdns(HOME, LAN, &packed), [], "one that unpacks to far more than it is");
}

#[test]
fn an_answer_to_a_search_is_withheld_once_its_group_may_no_longer_connect() {
    let mut net = Net::new();
    net.ssdp(device(HOME, 50000), LAN, SEARCH);

    net.discovery.set_groups(vec![group("home", HOME, &["home"]), group("things", THINGS, &["things"])]);

    assert_eq!(net.hears(Protocol::Ssdp, device(THINGS, 1900), LAN, false, TV.as_bytes()), []);

    // Home's subnet is another's now, who may not connect to Things.
    let elsewhere = Ipv4Addr::new(192, 168, 45, 1);
    let home = group("home", elsewhere, &["home", "things"]);
    net.discovery.set_groups(vec![home, group("visitors", HOME, &[]), group("things", THINGS, &["things"])]);
    let held = [(LAN, [HOME, THINGS, elsewhere].map(|address| Held { address, prefix: 24 }).to_vec())];
    let (from, message) = (device(THINGS, 1900), TV.as_bytes());
    let answer = Received { protocol: Protocol::Ssdp, message, from, interface: LAN, to_everyone: false };
    assert_eq!(net.discovery.pass(answer, &held, net.now), []);
}

#[test]
fn no_device_passes_for_the_box_in_another_group() {
    let mut net = Net::new();
    let claims = |name: &[u8]| message(0x8400, &[], [&[record(name, A, 120, &[192, 168, 43, 20])], &[], &[]]);

    assert_eq!(net.mdns(THINGS, LAN, &claims(&name(&["Router", "local"]))), []);
    assert_eq!(net.mdns(THINGS, LAN, &claims(&name(&["1", "42", "168", "192", "in-addr", "arpa"]))), []);
    let lans = claims(&name(&["1", "37", "168", "192", "in-addr", "arpa"]));
    assert_eq!(net.mdns(THINGS, LAN, &lans), [], "an address of no group's");
    let [harmless, router] =
        [["printer", "local"], ["router", "local"]].map(|n| record(&name(&n), A, 120, &[192, 168, 43, 20]));
    let hidden = message(0x8400, &[], [&[harmless], &[router], &[]]);
    assert_eq!(net.mdns(THINGS, LAN, &hidden), [], "in the authority section");
    let own = record(&name(&["20", "43", "168", "192", "in-addr", "arpa"]), PTR, 120, &name(&["router", "local"]));
    assert_eq!(net.mdns(THINGS, LAN, &message(0x8400, &[], [&[own], &[], &[]])), [], "as its address's name");
    let listed = record(&name(&["_http", "_tcp", "local"]), PTR, 4500, &name(&["wrenway", "_http", "_tcp", "local"]));
    assert_eq!(net.mdns(THINGS, LAN, &message(0x8400, &[], [&[listed], &[], &[]])), [], "as a web site");
}

const SEARCH: &str = "M-SEARCH * HTTP/1.1\r\nHost: 239.255.255.250:1900\r\nMan: \"ssdp:discover\"\r\nMX: 30\r\n\
                      ST: urn:dial-multiscreen-org:service:dial:1\r\nCPFN.UPNP.ORG: Somebody's phone\r\n\r\n";
const TV: &str = "HTTP/1.1 200 OK\r\nLOCATION: http://192.168.43.20:8008/dd.xml\r\n\
                  ST: urn:dial-multiscreen-org:service:dial:1\r\n\r\n";

#[test]
fn an_ssdp_search_goes_on_in_the_boxs_name_and_each_answer_back_to_whoever_searched_for_it() {
    let mut net = Net::new();
    let (phone, tv) = (device(HOME, 50000), device(THINGS, 1900));

    let passed = net.ssdp(phone, HOME_VLAN, SEARCH);

    assert_eq!(networks(&passed), [(LAN, HOME), (LAN, THINGS), (THINGS_VLAN, THINGS)]);
    let search = String::from_utf8(passed[0].message.clone()).unwrap();
    assert!(
        search.contains("ST: urn:dial-multiscreen-org:service:dial:1\r\n") && search.contains("MX: 5\r\n"),
        "{search}"
    );
    assert!(!search.contains("phone"), "it doesn't say who asks");

    let answers = |net: &mut Net, from, message: &str| net.hears(Protocol::Ssdp, from, LAN, false, message.as_bytes());
    let answer = answers(&mut net, tv, TV);
    let expected = Passed { protocol: Protocol::Ssdp, message: TV.into(), interface: HOME_VLAN, from: HOME, to: phone };
    assert_eq!(answer, [expected]);
    assert_eq!(answers(&mut net, tv, TV), [], "nor does an answer make a loop");
    net.later(ONCE_WITHIN);
    assert_eq!(answers(&mut net, tv, &TV.replace("dial:1", "other:1")), [], "nobody searched for that");
    assert_eq!(answers(&mut net, device(VISITORS, 1900), TV), [], "Home may not connect to Visitors");
    net.later(Duration::from_secs(8));
    assert_eq!(answers(&mut net, tv, TV), [], "too late");
}

#[test]
fn an_ssdp_announcement_goes_to_the_groups_that_may_connect_to_the_device() {
    let mut net = Net::new();
    let alive = "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nNTS: ssdp:alive\r\n\r\n";

    let passed = net.ssdp(device(THINGS, 1900), THINGS_VLAN, alive);

    assert_eq!(networks(&passed), [(LAN, HOME), (LAN, THINGS), (HOME_VLAN, HOME)]);
    assert!(passed.iter().all(|p| p.message == alive.as_bytes()));
    assert_eq!(net.ssdp(device(VISITORS, 1900), LAN, alive), []);
    assert_eq!(net.ssdp(device(HOME, 1900), LAN, "GET / HTTP/1.1\r\n\r\n"), []);
}
