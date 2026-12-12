//! The size of every terminal from the panel it sits in, each time the layout settles
//! (moved out of `mod.rs`, which is at its size limit; nothing changed).

use super::*;

impl App {
    pub fn resize_terminals(&mut self) {
        if self.show_bottom_terminal && self.motion.bottom_terminal_stable() {
            self.bottom_terminal
                .resize(inner_size(self.regions.bottom_terminal));
        }
        if self.show_right_terminal && self.motion.right_terminal_stable() {
            self.right_terminal
                .resize(inner_size(self.regions.right_terminal));
        }
    }
}
