//! Normalized screen crop shared by the texture shader, hit testing and the HUD.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MobilePointerMode {
    #[default]
    Trackpad,
    DirectTouch,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportTransform {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}
impl Default for ViewportTransform {
    fn default() -> Self {
        Self {
            zoom: 1.,
            pan_x: 0.,
            pan_y: 0.,
        }
    }
}
impl ViewportTransform {
    /// Local viewport fractions to full remote desktop fractions.
    pub fn to_remote(self, x: f64, y: f64) -> (f32, f32) {
        (
            (self.pan_x + x.clamp(0., 1.) / self.zoom).clamp(0., 1.) as f32,
            (self.pan_y + y.clamp(0., 1.) / self.zoom).clamp(0., 1.) as f32,
        )
    }
    pub fn to_view(self, (x, y): (f32, f32)) -> (f64, f64) {
        (
            (f64::from(x) - self.pan_x) * self.zoom,
            (f64::from(y) - self.pan_y) * self.zoom,
        )
    }
    fn position(&mut self, zoom: f64, x: f64, y: f64) {
        if !(zoom.is_finite() && x.is_finite() && y.is_finite()) {
            return;
        }
        self.zoom = zoom.clamp(1., 5.);
        let max = 1. - 1. / self.zoom;
        self.pan_x = x.clamp(0., max);
        self.pan_y = y.clamp(0., max);
    }
    pub fn center_on(&mut self, target: (f32, f32), zoom: f64) {
        let half = 0.5 / zoom.clamp(1., 5.);
        self.position(zoom, target.0 as f64 - half, target.1 as f64 - half);
    }
    /// Keep the desktop point under the old pinch midpoint under the new one.
    pub fn pinch(&mut self, old: (f64, f64), new: (f64, f64), factor: f64) {
        let zoom = (self.zoom * factor).clamp(1., 5.);
        self.position(
            zoom,
            self.pan_x + old.0 / self.zoom - new.0 / zoom,
            self.pan_y + old.1 / self.zoom - new.1 / zoom,
        );
    }
    pub fn trackpad(&mut self, cursor: (f32, f32), dx: f64, dy: f64) -> (f32, f32) {
        let x = (cursor.0 as f64 + dx / self.zoom).clamp(0., 1.);
        let y = (cursor.1 as f64 + dy / self.zoom).clamp(0., 1.);
        let span = 1. / self.zoom;
        self.position(
            self.zoom,
            self.pan_x.clamp(x - span, x),
            self.pan_y.clamp(y - span, y),
        );
        (x as f32, y as f32)
    }
}
