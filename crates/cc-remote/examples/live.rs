//! Runs only this module, with the real programs of this PC: `cargo run -p cc-remote --example live -- 60`
//!
//! Opens no window. The buttons on the page are real, so tap with care. Close the installed copy first, or turn its
//! Remote off, as both listen on the same port.

use cc_core::{App, Ctx, Event, Module, ModuleDef, Part, Result};
use std::time::Duration;

static MODULES: &[ModuleDef] = &[
    ModuleDef {
        id: "remote",
        name: "Remote",
        about: "",
        listed: true,
        parts: &[Part { name: "remote", load: cc_remote::load }],
    },
    ModuleDef { id: "end", name: "", about: "", listed: false, parts: &[Part { name: "end", load: End::load }] },
];

/// Ends the program when its time is up.
struct End(Ctx);

impl End {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        for module in ctx.modules() {
            println!("{}: {:?}", module.name, module.state);
        }
        let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
        ctx.once(1, Duration::from_secs(seconds));
        Ok(Box::new(End(ctx.clone())))
    }
}

impl Module for End {
    fn event(&mut self, event: Event) {
        if let Event::Timer(_) = event {
            self.0.quit();
        }
    }
}

fn main() -> Result<()> {
    // A config of its own, with shortcuts the installed copy does not hold.
    let path = std::env::temp_dir().join("cc-remote-live.toml");
    std::fs::write(&path, "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n")?;
    App::with_config(MODULES, |_| {}, path.clone())?.run();
    Ok(std::fs::remove_file(path)?)
}
