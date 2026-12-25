//! The search engines that keep their safe search on for a network whose resolver answers their names as
//! another, as each says itself:
//!
//! - Google: <https://support.google.com/websearch/answer/186669>, for each of its own addresses
//!   (<https://www.google.com/supported_domains>);
//! - Bing: <https://support.microsoft.com/topic/946059ed-992b-46a0-944a-28e8fb8f1814>;
//! - DuckDuckGo: <https://duckduckgo.com/duckduckgo-help-pages/features/safe-search>.

use wrenway_plugin::Instead;

/// What Google's addresses end with, after `google.`.
const GOOGLE: &str = "com ad ae com.af com.ag al am co.ao com.ar as at com.au az ba com.bd be bf bg com.bh bi bj \
    com.bn com.bo com.br bs bt co.bw by com.bz ca cd cf cg ch ci co.ck cl cm cn com.co co.cr com.cu cv com.cy cz de \
    dj dk dm com.do dz com.ec ee com.eg es com.et fi com.fj fm fr ga ge gg com.gh com.gi gl gm gr com.gt gy com.hk \
    hn hr ht hu co.id ie co.il im co.in iq is it je com.jm jo co.jp co.ke com.kh ki kg co.kr com.kw kz la com.lb li \
    lk co.ls lt lu lv com.ly co.ma md me mg mk ml com.mm mn com.mt mu mv mw com.mx com.my co.mz com.na com.ng \
    com.ni ne nl no com.np nr nu co.nz com.om com.pa com.pe com.pg com.ph com.pk pl pn com.pr ps pt com.py com.qa \
    ro ru rw com.sa com.sb sc se com.sg sh si sk com.sl sn so sm sr st com.sv td tg co.th com.tj tl tm tn to com.tr \
    tt com.tw co.tz com.ua co.ug co.uk com.uy co.uz com.vc co.ve co.vi com.vn vu ws rs co.za co.zm co.zw cat";

/// The names answered as ever though one above them is answered as another: what DuckDuckGo's pages are
/// made of.
pub const KEPT: [&str; 4] =
    ["links.duckduckgo.com", "external-content.duckduckgo.com", "improving.duckduckgo.com", "icons.duckduckgo.com"];

/// Each search engine's names, and the one that keeps its safe search on.
pub fn safe() -> Vec<Instead> {
    let instead = |names: Vec<String>, by: &str| Instead { names, by: by.into() };
    vec![
        instead(
            GOOGLE.split_whitespace().map(|end| format!("www.google.{end}")).collect(),
            "forcesafesearch.google.com",
        ),
        instead(vec!["www.bing.com".into(), "edgeservices.bing.com".into()], "strict.bing.com"),
        instead(vec!["duckduckgo.com".into()], "safe.duckduckgo.com"),
    ]
}
