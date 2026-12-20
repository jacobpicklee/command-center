//! Single cases first, then rankings over a realistic list of apps.

use super::*;

const CHROME_LAST: &str = "Help cure hope raise on mind entity Chrome";
const CANDY: &str = "Candy Crush Saga from King";
const SSMS: &str = "Microsoft SQL Server Management Studio";
const VSCODE: &str = "Visual Studio Code";

/// The score before the precision cut, 0 when nothing matched.
fn score(query: &str, text: &str) -> i32 {
    raw(query, text).map_or(0, |m| m.score)
}

/// The score after the precision cut.
fn filtered(query: &str, text: &str) -> i32 {
    fuzzy(query, text).map_or(0, |m| m.score)
}

#[test]
fn orders_partial_matches() {
    let sources = ["file open in browser-test", "Install Package", "add new bsd", "Inste", "aac"];
    let mut results: Vec<_> = sources.iter().map(|s| (score("inst", s), *s)).filter(|r| r.0 > 0).collect();
    results.sort_by_key(|r| std::cmp::Reverse(r.0));
    let names: Vec<_> = results.iter().map(|r| r.1).collect();
    assert_eq!(names, ["Inste", "Install Package", "file open in browser-test"]);
}

#[test]
fn missing_characters_score_nothing() {
    assert_eq!(score("Chrome", "Can have rum only in my glass"), 0);
}

#[test]
fn standard_scores() {
    let cases = [
        ("Chrome", "Chrome", 157),
        ("Chrome", "Last is chrome", 145),
        ("chro", CHROME_LAST, 50),
        ("chr", CHROME_LAST, 30),
        ("Chrome", "Uninstall or change programs on your computer", 21),
        ("Chrome", CANDY, 0),
        ("sql", SSMS, 109),
        ("sql  manag", SSMS, 120),
    ];
    for (query, text, expected) in cases {
        assert_eq!(score(query, text), expected, "{query} / {text}");
    }
}

#[test]
fn precision_levels() {
    const REGULAR: i32 = 50;
    const LOW: i32 = 20;
    let cases = [
        ("goo", "Google Chrome", REGULAR, true),
        ("chr", "Google Chrome", LOW, true),
        ("chr", "Chrome", REGULAR, true),
        ("chr", CHROME_LAST, REGULAR, false),
        ("chr", CHROME_LAST, LOW, true),
        ("chr", CANDY, REGULAR, false),
        ("chr", CANDY, 0, true),
        ("ccs", CANDY, LOW, true),
        ("cand", CANDY, REGULAR, true),
        ("cand", CHROME_LAST, REGULAR, false),
        ("vsc", VSCODE, REGULAR, true),
        ("vs", VSCODE, REGULAR, true),
        ("vc", VSCODE, REGULAR, true),
        ("vts", VSCODE, REGULAR, false),
        ("vcs", VSCODE, REGULAR, false),
        ("wt", "Windows Terminal From Microsoft Store", REGULAR, false),
        ("vsp", "Visual Studio 2019 Preview", REGULAR, true),
        ("vsp", "2019 Visual Studio Preview", REGULAR, true),
        ("2019p", "Visual Studio 2019 Preview", REGULAR, true),
        ("exce", "OverLeaf-Latex: An online LaTeX editor", REGULAR, false),
        ("term", "Windows Terminal (Preview)", REGULAR, true),
        ("sql s managa", SSMS, REGULAR, false),
        ("sql' s manag", SSMS, REGULAR, false),
        ("sql s manag", SSMS, REGULAR, true),
        ("sql manag", SSMS, REGULAR, true),
        ("sql", SSMS, REGULAR, true),
        ("sql serv", SSMS, REGULAR, true),
        ("servez", SSMS, REGULAR, false),
        ("sql servz", SSMS, REGULAR, false),
        ("sql serv man", SSMS, REGULAR, true),
        ("sql studio", SSMS, REGULAR, true),
        ("mic", SSMS, REGULAR, true),
        ("mssms", SSMS, REGULAR, true),
        ("msms", SSMS, REGULAR, true),
        ("chr", "Shutdown", REGULAR, false),
        ("chr", "Change settings for text-to-speech and for speech recognition (if installed).", REGULAR, false),
        ("ch r", "Change settings for text-to-speech and for speech recognition (if installed).", REGULAR, true),
        ("a test", "This is a test", REGULAR, true),
        ("test", "This is a test", REGULAR, true),
        ("cod", VSCODE, REGULAR, true),
        ("code", VSCODE, REGULAR, true),
        ("codes", "Visual Studio Codes", REGULAR, true),
    ];
    for (query, text, level, met) in cases {
        let got = score(query, text);
        assert_eq!(got >= level, met, "{query} / {text}: {got} against {level}");
    }
}

#[test]
fn start_of_a_word_weighs_more() {
    let cases = [
        ("man", "Task Manager", "eManual"),
        ("term", "Windows Terminal", "Character Map"),
        ("winterm", "Windows Terminal", "Cygwin64 Terminal"),
        ("red", "red colour", "metro red"),
        ("red", "this red colour", "this colour red"),
        ("red", "this red colour", "this colour is very red"),
        ("red", "this red colour", "this colour is surprisingly super awesome red and cool"),
        (
            "red",
            "this colour is surprisingly super red very and cool",
            "this colour is surprisingly super very red and cool",
        ),
        ("vim", "Vim", "Vim Diff"),
    ];
    for (query, better, worse) in cases {
        let (a, b) = (filtered(query, better), filtered(query, worse));
        assert!(a > b, "{query}: {better} {a} should beat {worse} {b}");
    }
}

#[test]
fn acronym_scores() {
    let cases = [
        ("vsc", VSCODE, 100),
        ("jbr", "JetBrain Rider", 100),
        ("jr", "JetBrain Rider", 66),
        ("vs", "Visual Studio", 100),
        ("vs", "Visual Studio Preview", 66),
        ("vsp", "Visual Studio Preview", 100),
        ("pc", "postman canary", 100),
        ("psc", "Postman super canary", 100),
        ("psc", "Postman super Canary", 100),
        ("vsp", "Visual Studio", 0),
        ("vps", "Visual Studio", 0),
        ("Chrome", CHROME_LAST, 75),
        ("vs2", "Visual Studio 2019", 100),
        ("vs19", "Visual Studio 2019", 100),
        ("vs2019", "Visual Studio 2019", 100),
        ("v29", "Visual Studio 2019", 66),
        ("v2019", "Visual Studio 2019", 66),
        ("v19", "Visual Studio 2019", 66),
        ("vs19", "Visual Studio 2018", 0),
        ("vs19", "Visual Studio 19", 100),
        ("vs2019", "VisualStudio2019", 100),
        ("vs2019", "visualStudio2019", 100),
    ];
    for (query, text, expected) in cases {
        assert_eq!(filtered(query, text), expected, "{query} / {text}");
    }
}

const INSTALLED: &[&str] = &[
    "Developer Command Prompt for VS 2022",
    "Developer PowerShell for VS 2022",
    "Discord",
    "Discord Phoenix",
    "DiscordBotClient",
    "Game Bar",
    "Get Help",
    "Get Started",
    "Global Flags (X64)",
    "Microsoft Edge",
    "Microsoft Store",
    "Microsoft To Do",
    "Visual Studio Code",
    "Visual Studio Installer",
    "VALORANT",
    "Windows Defender Firewall with Advanced Security",
    "Windows PowerShell",
    "Wireless Display",
];

/// Best first; equal scores go to the shorter name.
fn best(query: &str) -> &'static str {
    let ranked = INSTALLED.iter().filter_map(|&name| fuzzy(query, name).map(|m| (m.score, name)));
    ranked.max_by_key(|&(score, name)| (score, std::cmp::Reverse(name.len()))).map_or("", |r| r.1)
}

#[test]
fn finds_installed_apps() {
    assert_eq!(best("vsc"), "Visual Studio Code");
    assert_eq!(best("edge"), "Microsoft Edge");
    assert_eq!(best("disc"), "Discord");
    assert_eq!(best("phoe"), "Discord Phoenix");
    assert_eq!(best("powersh"), "Windows PowerShell");
}

#[test]
fn hits_point_at_the_matched_characters() {
    assert_eq!(fuzzy("vsc", VSCODE).unwrap().hits, [0, 7, 14]);
    assert_eq!(fuzzy("edge", "Microsoft Edge").unwrap().hits, [10, 11, 12, 13]);
    // Counted in chars, not bytes.
    assert_eq!(fuzzy("uni", "Intel® Unison™").unwrap().hits, [7, 8, 9]);
    assert_eq!(fuzzy("넥", "넥슨").unwrap().hits, [0]);
}

#[test]
fn empty_and_oversized_input() {
    assert_eq!(fuzzy("", "Chrome"), None);
    assert_eq!(fuzzy("   ", "Chrome"), None);
    assert_eq!(fuzzy("a", ""), None);
    let long = format!("{}Needle", "x ".repeat(200));
    // Past the stack buffer; scored low only because the word comes so late.
    assert_eq!(raw("needle", &long).map(|m| m.hits[0]), Some(400));
    assert_eq!(fuzzy(&"a".repeat(200), &"a".repeat(200)).unwrap().hits.len(), 200);
}

#[test]
fn a_keystroke_over_every_app_is_fast() {
    let names: Vec<String> = (0..250).map(|i| format!("{} {i}", INSTALLED[i % INSTALLED.len()])).collect();
    let start = std::time::Instant::now();
    let mut found = 0;
    for _ in 0..20 {
        for query in ["e", "vsc", "windows power", "zzz"] {
            found += names.iter().filter(|n| fuzzy(query, n).is_some()).count();
        }
    }
    let each = start.elapsed() / 80;
    assert!(found > 0);
    // Generous: the dev profile is several times slower than release.
    assert!(each < std::time::Duration::from_millis(5), "{each:?} per keystroke");
}
