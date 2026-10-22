//! A client can pause graphics without ending its authenticated desktop.
pub struct Output {
    enabled: bool,
    redraw: bool,
}
impl Default for Output {
    fn default() -> Self {
        Self {
            enabled: true,
            redraw: true,
        }
    }
}
impl Output {
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn redraw(&self) -> bool {
        self.redraw
    }
    pub fn refresh(&mut self) {
        self.redraw = true;
    }
    pub fn allow(&mut self, enabled: bool) -> bool {
        let changed = self.enabled != enabled;
        self.enabled = enabled;
        if enabled {
            self.refresh();
        }
        changed
    }
    pub fn rendered(&mut self) {
        self.redraw = false;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_paused_client_resumes_with_a_full_redraw_even_if_pixels_did_not_change() {
        let mut output = Output::default();
        assert!(output.enabled() && output.redraw());
        output.rendered();
        assert!(!output.redraw());
        assert!(output.allow(false));
        assert!(!output.enabled());
        assert!(!output.allow(false));
        assert!(output.allow(true));
        assert!(output.enabled() && output.redraw());
        output.rendered();
        output.allow(true);
        assert!(output.redraw());
    }
    #[test]
    fn refresh_while_paused_never_unpauses_the_client() {
        let mut output = Output::default();
        output.rendered();
        output.allow(false);
        output.refresh();
        assert!(!output.enabled() && output.redraw());
        output.allow(true);
        assert!(output.enabled() && output.redraw());
    }
}
