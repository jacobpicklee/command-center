//! What happens when the pointer rests on something: a tip, and the app's own popup for tray icons.

use crate::view::*;
use crate::{Bar, RESTED, TopBar, cursor, text};
use cc_core::{Id, Style, Tip, theme};
use cc_sys::network::Link;

/// A `Tip` writes in this style, and cuts lines that are wider than this.
const STYLE: Style = Style::new(12.0, theme::TEXT);
const WIDEST: f32 = 360.0;

impl TopBar {
    /// The pointer has been on the same item for a moment.
    pub(crate) fn rested(&mut self) {
        let Some((surface, id)) = self.hover else { return };
        if let (Some(icon), Some(tray)) = (self.tray_icon(surface, id), &self.tray) {
            tray.hover(icon.key, cursor());
        }
        if self.popup.is_none() {
            self.open_tip();
        }
    }

    fn open_tip(&mut self) {
        let Some((surface, id)) = self.hover else { return };
        let Some(bar) = self.bars.iter().find(|b| b.surface.id() == surface) else { return };
        let (Some(text), Some(anchor)) = (self.tip_text(bar, id), bar.anchor(id)) else { return self.close_tip() };
        // The old tip closes after the new one has opened, so there is no gap.
        self.tip = Tip::open(&self.ctx, &bar.monitor, anchor, &text).ok().map(|tip| (tip, text));
    }

    /// Follows a text that changes while the pointer rests there, such as the progress of a download.
    pub(crate) fn refresh_tip(&mut self) {
        let (Some((_, shown)), Some((surface, id))) = (&self.tip, self.hover) else { return };
        let bar = self.bars.iter().find(|b| b.surface.id() == surface);
        if bar.and_then(|b| self.tip_text(b, id)).as_ref() != Some(shown) {
            self.open_tip();
        }
    }

    /// What the bar itself does not say.
    fn tip_text(&self, bar: &Bar, id: Id) -> Option<String> {
        let text = match id {
            MEDIA => self.whole_song(bar)?,
            NETWORK => {
                let name = match &self.link.link {
                    Link::None => return Some("Not connected".into()),
                    Link::Ethernet => "Ethernet",
                    Link::Wifi { ssid, .. } => ssid,
                };
                if self.link.internet { name.into() } else { format!("{name}\nNo internet") }
            }
            VOLUME => self.level.tip(),
            TRAY.. => self.tray_icon(bar.surface.id(), id)?.tip.clone(),
            _ => return None,
        };
        (!text.trim().is_empty()).then_some(text)
    }

    /// The title and the artist, if this bar cuts them.
    fn whole_song(&self, bar: &Bar) -> Option<String> {
        let playing = self.playing.as_ref()?;
        let width = bar.monitor.rect.w as f32 / bar.monitor.scale;
        let cut = bar.drawn.as_ref()?.layout(width, cc_core::measure).media?.cut;
        let fits = |line: &str| cc_core::measure(line, &STYLE) <= WIDEST;
        cut.then(|| text::whole(&playing.title, &playing.artist, fits))
    }

    pub(crate) fn close_tip(&mut self) {
        self.ctx.cancel(RESTED);
        self.tip = None;
    }

    pub(crate) fn unhover(&mut self) {
        self.hover = None;
        self.close_tip();
        if let Some(tray) = &self.tray {
            tray.leave();
        }
    }
}
