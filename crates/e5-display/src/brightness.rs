//! Automatic brightness.
//!
//! Eyes judge light by ratio, so the level follows the logarithm of the room light. The endpoints are
//! our own starting values and have not been tried on a device.

/// Settings for [`Dimmer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimmerConfig {
    /// Room light, in lux, at and below which the display is at its darkest.
    pub dark_lux: f32,
    /// Room light, in lux, at and above which it is at its brightest.
    pub bright_lux: f32,
    /// Darkest level, 1 to 255.
    pub min_level: u8,
    /// Brightest level.
    pub max_level: u8,
    /// Time to cover about two thirds of a change.
    pub settle_ms: f32,
}

impl Default for DimmerConfig {
    fn default() -> Self {
        Self { dark_lux: 2.0, bright_lux: 800.0, min_level: 4, max_level: 255, settle_ms: 1500.0 }
    }
}

/// Turns light readings into a steady display level.
#[derive(Clone, Debug)]
pub struct Dimmer {
    config: DimmerConfig,
    position: Option<f32>,
    level: u8,
}

impl Dimmer {
    /// Starts at the darkest level until the first reading arrives.
    pub fn new(config: DimmerConfig) -> Self {
        Self { config, position: None, level: config.min_level.max(1) }
    }

    /// The current level.
    pub fn level(&self) -> u8 {
        self.level
    }

    /// Takes a reading made `elapsed_ms` after the last one. A missing or senseless reading keeps the level.
    pub fn update(&mut self, lux: Option<f32>, elapsed_ms: u64) -> u8 {
        let Some(lux) = lux.filter(|l| l.is_finite() && *l >= 0.0) else {
            return self.level;
        };
        let target = self.position_for(lux);
        let position = match self.position {
            None => target,
            Some(now) => {
                let share = 1.0 - (-(elapsed_ms as f32) / self.config.settle_ms.max(1.0)).exp();
                now + (target - now) * share
            }
        };
        self.position = Some(position);
        let exact = self.level_for(position);
        // Move only when clearly past the next step, so noise at a boundary does not flicker.
        if (exact - f32::from(self.level)).abs() > 0.75 {
            self.level = exact.round().clamp(1.0, 255.0) as u8;
        }
        self.level
    }

    /// 0.0 (dark room) to 1.0 (bright room), even in ratio.
    fn position_for(&self, lux: f32) -> f32 {
        let dark = self.config.dark_lux.max(0.01);
        let bright = self.config.bright_lux.max(dark * 1.01);
        ((lux.max(dark) / dark).ln() / (bright / dark).ln()).clamp(0.0, 1.0)
    }

    /// Equal steps in position are equal ratios in level.
    fn level_for(&self, position: f32) -> f32 {
        let min = f32::from(self.config.min_level.max(1));
        let max = f32::from(self.config.max_level).max(min);
        min * (max / min).powf(position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(lux: f32) -> u8 {
        Dimmer::new(DimmerConfig::default()).update(Some(lux), 0)
    }

    #[test]
    fn covers_the_range_in_order() {
        assert_eq!((settled(0.0), settled(2.0), settled(800.0), settled(1e9)), (4, 4, 255, 255));
        let levels: Vec<u8> = (0..1000).map(|l| settled(l as f32)).collect();
        assert!(levels.is_sorted());
        assert!(settled(40.0) < 60, "a dim room stays well below half");
    }

    #[test]
    fn changes_smoothly_and_settles() {
        let mut d = Dimmer::new(DimmerConfig::default());
        d.update(Some(2.0), 0);
        let mut last = d.level();
        for _ in 0..200 {
            let now = d.update(Some(800.0), 100);
            assert!(now >= last);
            last = now;
        }
        assert!(last >= 254);
    }

    #[test]
    fn noise_does_not_flicker() {
        let mut d = Dimmer::new(DimmerConfig::default());
        (0..100).for_each(|_| _ = d.update(Some(50.0), 100));
        let mut changes = 0;
        for i in 0..1000 {
            let before = d.level();
            changes += u32::from(d.update(Some(if i % 2 == 0 { 49.0 } else { 51.0 }), 100) != before);
        }
        assert!(changes <= 1, "{changes} changes");
    }

    #[test]
    fn bad_readings_are_ignored() {
        let mut d = Dimmer::new(DimmerConfig::default());
        d.update(Some(100.0), 0);
        let level = d.level();
        for bad in [None, Some(f32::NAN), Some(f32::INFINITY), Some(-1.0)] {
            assert_eq!(d.update(bad, 1000), level);
        }
    }
}
