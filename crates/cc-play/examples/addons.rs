//! World of Warcraft's addons on this PC. Without arguments it only reads: what is installed, without the internet.
//!
//! `addons key <file>` keeps the CurseForge key that is in a file, as the page would. `addons check` asks CurseForge
//! for updates, `addons search <retail|forever> <text>` searches. `addons update <retail|forever> <number>` and
//! `addons remove <retail|forever> <number>` **change the real addons.**

use cc_play::addons;
use cc_play::wow::{Install, Wow};
use std::error::Error;
use std::sync::atomic::AtomicBool;

fn main() -> Result<(), Box<dyn Error>> {
    let install = Install::find().ok_or("World of Warcraft or Battle.net is not installed")?;
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let game = |name: &str| Wow::ALL.into_iter().find(|w| w.name().eq_ignore_ascii_case(name)).ok_or("which game?");
    match arguments.as_slice() {
        [] => {
            for wow in Wow::ALL {
                let all = addons::installed(&install, wow)?;
                println!("{}: {}", wow.name(), all.len());
                all.iter().for_each(|a| println!("  {} {}", a.id, a.name));
            }
        }
        ["key", file] => addons::set_key(&std::fs::read_to_string(file)?)?,
        ["check"] => {
            for wow in Wow::ALL {
                println!("{}", wow.name());
                for a in addons::check(&install, wow)? {
                    println!("  {} {}: {:?} {}", a.id, a.name, a.state, a.missing.join(", "));
                }
            }
        }
        ["search", wow, text] => {
            for hit in addons::search(game(wow)?, text)? {
                println!("{} {}: {}", hit.id, hit.name, hit.about);
            }
        }
        ["plan", wow, id] => println!("{:?}", addons::plan(&install, game(wow)?, id.parse()?)?),
        ["update", wow, id] => addons::update(&install, game(wow)?, id.parse()?, &AtomicBool::new(false))?,
        ["remove", wow, id] => addons::remove(&install, game(wow)?, id.parse()?)?,
        _ => return Err("see the top of examples/addons.rs".into()),
    }
    Ok(())
}
