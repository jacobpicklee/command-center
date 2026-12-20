//! What a toast's XML says beyond the text the listener gives us.
//! Schema: https://learn.microsoft.com/uwp/schemas/tiles/toastschema/schema-root

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Data::Xml::Dom::{IXmlNode, XmlDocument, XmlElement};
use windows::UI::Notifications::ToastNotificationManager;
use windows::core::{HSTRING, Interface, Result, h};

#[derive(Debug, Default, PartialEq)]
pub struct Toast {
    /// The same lines the listener returns, which is how the two are matched: the history has no listener ids.
    pub texts: Vec<String>,
    /// Lines inside groups, which the listener leaves out.
    pub grouped: Vec<String>,
    pub attribution: String,
    pub launch: String,
    /// `foreground`, `background`, `protocol` or `system`.
    pub activation: String,
    pub logo: Option<String>,
    pub time: Option<SystemTime>,
}

impl Toast {
    pub fn parse(doc: &XmlDocument) -> Option<Toast> {
        let root = doc.DocumentElement().ok()?;
        let mut toast = Toast {
            launch: attr(&root, h!("launch")),
            activation: attr(&root, h!("activationType")),
            time: parse_time(&attr(&root, h!("displayTimestamp"))),
            ..Default::default()
        };
        if toast.activation.is_empty() {
            toast.activation = "foreground".into();
        }
        let Some(binding) = binding(&root) else { return Some(toast) };
        // The Windows 8 templates have one image without a placement, drawn where the logo goes.
        let old = attr(&binding, h!("template")).starts_with("ToastImageAndText");
        for element in children(&binding) {
            let placement = attr(&element, h!("placement"));
            match element.TagName().unwrap_or_default().to_string_lossy().as_str() {
                "text" => {
                    let text = text_of(&element);
                    if placement == "attribution" {
                        toast.attribution = text;
                    } else if !text.is_empty() {
                        toast.texts.push(text);
                    }
                }
                "group" => {
                    let columns = children(&element).flat_map(|column| children(&column));
                    toast.grouped.extend(columns.filter(|e| named(e, h!("text"))).map(|e| text_of(&e)));
                    toast.grouped.retain(|line| !line.is_empty());
                }
                "image" if toast.logo.is_none() && (old || placement == "appLogoOverride") => {
                    toast.logo = Some(attr(&element, h!("src"))).filter(|src| !src.is_empty());
                }
                _ => {}
            }
        }
        Some(toast)
    }
}

/// The newest `count` toasts of an app, newest first.
pub fn history(aumid: &str, count: usize) -> Vec<Toast> {
    if aumid.is_empty() {
        return Vec::new();
    }
    let toasts = ToastNotificationManager::History().and_then(|h| h.GetHistoryWithId(&HSTRING::from(aumid)));
    match toasts {
        // Windows keeps up to 100 entries per app but empties all except the newest 20; those do not parse.
        Ok(toasts) => toasts.into_iter().filter_map(|t| Toast::parse(&t.Content().ok()?)).take(count).collect(),
        Err(e) => {
            cc_base::log!("no toast history for {aumid}: {:?}", e.code());
            Vec::new()
        }
    }
}

/// Takes out the toast with these lines. Both lists are newest first, so equal texts pair up in order.
pub fn take_match(toasts: &mut Vec<Toast>, texts: &[String]) -> Option<Toast> {
    let index = toasts.iter().position(|t| t.texts == texts)?;
    Some(toasts.remove(index))
}

/// The first line is the title, as Windows draws it.
pub fn title_and_body(texts: &[String], grouped: &[String]) -> (String, String) {
    let mut lines = texts.iter().chain(grouped).map(String::as_str);
    let title = lines.next().unwrap_or_default().to_string();
    (title, lines.collect::<Vec<_>>().join("\n"))
}

pub fn load(xml: &str) -> Result<XmlDocument> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    Ok(doc)
}

pub fn attr(element: &XmlElement, name: &HSTRING) -> String {
    element.GetAttribute(name).unwrap_or_default().to_string_lossy()
}

pub fn children(node: &XmlElement) -> impl Iterator<Item = XmlElement> + use<> {
    let mut next = node.FirstChild().ok();
    std::iter::from_fn(move || {
        let node: IXmlNode = next.take()?;
        next = node.NextSibling().ok();
        Some(node)
    })
    .filter_map(|node| node.cast().ok())
}

fn text_of(element: &XmlElement) -> String {
    element.InnerText().unwrap_or_default().to_string_lossy().trim().to_string()
}

fn named(element: &XmlElement, name: &HSTRING) -> bool {
    element.TagName().is_ok_and(|n| n == *name)
}

/// A toast may carry old templates next to the generic one, which is what the listener reads.
fn binding(root: &XmlElement) -> Option<XmlElement> {
    let visual = children(root).find(|e| named(e, h!("visual")))?;
    let bindings: Vec<_> = children(&visual).filter(|e| named(e, h!("binding"))).collect();
    let generic = bindings.iter().position(|b| attr(b, h!("template")) == "ToastGeneric").unwrap_or(0);
    bindings.into_iter().nth(generic)
}

/// ISO 8601 as the toast schema uses it: `2026-12-20T18:30:00[.123][Z|+02:00]`. Without a zone it is UTC.
fn parse_time(text: &str) -> Option<SystemTime> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<u16>().ok().map(i64::from);
    let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if separators.iter().any(|&(i, c)| text.as_bytes().get(i) != Some(&c)) {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut zone = text.get(19..)?;
    if let Some(fraction) = zone.strip_prefix('.') {
        zone = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match (zone.get(..1), zone.get(1..)) {
        _ if zone.is_empty() || zone == "Z" => 0,
        (Some(sign @ ("+" | "-")), Some(rest)) => {
            let (h, m) = rest.split_once(':').or_else(|| rest.split_at_checked(2))?;
            let minutes = i64::from(h.parse::<u8>().ok()?) * 60 + m.parse::<u8>().map_or(0, i64::from);
            if sign == "+" { minutes } else { -minutes }
        }
        _ => return None,
    };
    // Days since 1970, with years starting in March so the leap day comes last.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + day - 1 - 719_468;
    let seconds = days * 86_400 + hour * 3600 + (minute - offset) * 60 + second;
    Some(UNIX_EPOCH + Duration::from_secs(seconds.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(xml: &str) -> Toast {
        Toast::parse(&load(xml).unwrap()).unwrap()
    }

    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn full_toast() {
        let t = parse(
            r#"<toast launch="id=1&amp;x=y" activationType="protocol" displayTimestamp="2026-01-02T03:04:05Z">
              <visual><binding template="ToastGeneric">
                <text>Title</text><text hint-maxLines="1"> Line one </text><text/><text>Line two</text>
                <text placement="attribution">via SMS</text>
                <group><subgroup><text>In a group</text><text/></subgroup><subgroup><image src="x"/></subgroup></group>
                <image placement="hero" src="C:\hero.png"/><image src="C:\inline.png"/>
                <image placement="appLogoOverride" hint-crop="circle" src="C:\logo.png"/>
              </binding></visual>
              <actions><action content="Reply" arguments="r"/></actions></toast>"#,
        );
        assert_eq!(t.texts, lines(&["Title", "Line one", "Line two"]));
        assert_eq!(t.attribution, "via SMS");
        assert_eq!((t.launch.as_str(), t.activation.as_str()), ("id=1&x=y", "protocol"));
        assert_eq!(t.logo.as_deref(), Some(r"C:\logo.png"));
        assert!(t.time.is_some());
        let body = "Line one\nLine two\nIn a group";
        assert_eq!(title_and_body(&t.texts, &t.grouped), ("Title".into(), body.into()));
    }

    #[test]
    fn one_line_or_none() {
        let t = parse("<toast><visual><binding template='ToastGeneric'><text>Only</text></binding></visual></toast>");
        assert_eq!(title_and_body(&t.texts, &t.grouped), ("Only".into(), String::new()));
        assert_eq!((t.activation.as_str(), t.logo), ("foreground", None));
        assert_eq!(title_and_body(&[], &[]), Default::default());
        assert!(parse("<toast/>").texts.is_empty());
        assert!(parse("<toast><visual/></toast>").texts.is_empty());
    }

    #[test]
    fn old_template_image_is_the_logo() {
        let xml = |template| {
            format!(
                "<toast><visual><binding template='{template}'><image id='1' src='a.png'/><text id='1'>T</text>\
                 </binding></visual></toast>"
            )
        };
        assert_eq!(parse(&xml("ToastImageAndText02")).logo.as_deref(), Some("a.png"));
        assert_eq!(parse(&xml("ToastGeneric")).logo, None);
    }

    #[test]
    fn generic_binding_wins() {
        let t = parse(
            "<toast><visual><binding template='ToastText01'><text>old</text></binding>
             <binding template='ToastGeneric'><text>new</text></binding></visual></toast>",
        );
        assert_eq!(t.texts, lines(&["new"]));
    }

    #[test]
    fn bad_xml_is_an_error() {
        for xml in ["", "<toast>", "not xml", "<!DOCTYPE a [<!ENTITY b 'c'>]><toast>&b;</toast>"] {
            assert!(load(xml).is_err(), "{xml}");
        }
        assert_eq!(Toast::parse(&XmlDocument::new().unwrap()), None);
    }

    #[test]
    fn equal_texts_pair_up_newest_first() {
        let toast = |launch: &str, text| Toast { launch: launch.into(), texts: lines(&[text]), ..Default::default() };
        let mut all = vec![toast("3", "same"), toast("2", "other"), toast("1", "same")];
        assert_eq!(take_match(&mut all, &lines(&["same"])).unwrap().launch, "3");
        assert_eq!(take_match(&mut all, &lines(&["same"])).unwrap().launch, "1");
        assert!(take_match(&mut all, &lines(&["same"])).is_none());
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn times() {
        let secs = |s| parse_time(s).map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_secs());
        assert_eq!(secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(secs("2000-02-29T12:00:00Z"), Some(951_825_600));
        assert_eq!(secs("2026-12-20T18:30:00.1234567Z"), Some(1_797_791_400));
        assert_eq!(secs("2026-12-20T20:30:00+02:00"), Some(1_797_791_400));
        assert_eq!(secs("2026-12-20T13:00:00-0530"), Some(1_797_791_400));
        assert_eq!(secs("2026-12-20T18:30:00"), Some(1_797_791_400));
        let bad = ["", "2026-12-20", "2026-13-01T00:00:00Z", "1969-01-01T00:00:00Z", "2026-12-20T18:30:00X"];
        for text in bad.into_iter().chain(["é026-12-20T18:30:00", "2026-12-20T18:30:00é"]) {
            assert_eq!(secs(text), None, "{text}");
        }
    }
}
