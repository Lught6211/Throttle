//! The voltage curve of the GPU: a list of points, each one says "this clock at this voltage".
//! We can not set a voltage. But we can move clocks to a point with less voltage.
//!
//! NVIDIA does not document these calls. MSI Afterburner and many open tools use them too.
//! The layout comes from the MIT licensed nvapi-rs project and from public notes on it.
//! So we trust nothing here: every size is checked by the driver and every write is read back.

use super::nvapi::{Api, Handle, ask, block, explain};
use super::{Volt, VoltRange};

const INFO: (u32, usize) = (0x507b_4b59, 6188);
const STATUS: (u32, usize) = (0x2153_7ad4, 7208);
const GET: (u32, usize) = (0x23f1_b133, 9248);
const SET: u32 = 0x0733_e009;
const VOLTS: (u32, usize) = (0x465f_9bcf, 76);

/// All lists start here, counted in numbers of 4 bytes.
const LIST: usize = 17;
/// Core clocks live in the first 128 points.
const POINTS: usize = 128;
/// Which points exist: 128 bits right after the version.
const MASK: std::ops::Range<usize> = 1..5;
/// Where the offset sits inside of a point, and how long a point is.
const OFFSET: (usize, usize) = (5, 9);
/// No tool moves a point further than this, in kHz.
const FURTHEST: i32 = 1_000_000;
/// The driver rounds clocks to steps of 15 MHz.
const SLACK: i32 = 15_000;

/// One point: number in the list, microvolts and kHz from the factory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub at: usize,
    pub uv: u32,
    pub khz: i32,
}

pub struct Curve {
    api: &'static Api,
    gpu: Handle,
    mask: [u32; 4],
    /// The points that belong to the core clock.
    ours: Vec<usize>,
    range: VoltRange,
}

// The handle is only a number for the driver. It works from every thread.
unsafe impl Send for Curve {}

impl Curve {
    pub fn open(pci_bus: u32) -> Result<Self, String> {
        let api = Api::get()?;
        let gpu = api.gpu(pci_bus)?;
        let mut info = block(INFO.1, 1);
        send(api, INFO.0, gpu, &mut info).map_err(explain)?;
        let mask: [u32; 4] = info[MASK].try_into().unwrap_or_default();
        let ours: Vec<usize> = (0..POINTS)
            .filter(|i| mask[i / 32] & (1 << (i % 32)) != 0)
            // Kind 0 that follows the voltage is the core clock. The rest is memory and video.
            .filter(|i| info[LIST + i * 6] == 0 && info[LIST + i * 6 + 1] == 1)
            .collect();
        let mut c = Self { api, gpu, mask, ours, range: VoltRange { min: 0, max: 0 } };
        let points = c.points()?;
        // A layout we do not know would give nonsense here. Then we stay away from it.
        let sane = points.len() >= 20
            && points.windows(2).all(|w| w[0].uv < w[1].uv && w[0].khz <= w[1].khz)
            && points
                .iter()
                .all(|p| (300_000..1_600_000).contains(&p.uv) && (0..5_000_000).contains(&p.khz));
        if !sane {
            return Err("this GPU has a voltage curve that Throttle does not know".into());
        }
        c.offsets()?;
        c.range =
            VoltRange { min: points[0].uv.div_ceil(1000), max: points[points.len() - 1].uv / 1000 };
        Ok(c)
    }

    pub fn range(&self) -> VoltRange {
        self.range
    }

    /// The curve as it is now.
    fn points(&self) -> Result<Vec<Point>, String> {
        let mut b = block(STATUS.1, 1);
        b[MASK].copy_from_slice(&self.mask);
        send(self.api, STATUS.0, self.gpu, &mut b).map_err(explain)?;
        Ok(self
            .ours
            .iter()
            .map(|i| Point { at: *i, uv: b[LIST + i * 7 + 2], khz: b[LIST + i * 7 + 1] as i32 })
            .collect())
    }

    fn control(&self) -> Result<Vec<u32>, String> {
        let mut b = block(GET.1, 1);
        b[MASK].copy_from_slice(&self.mask);
        send(self.api, GET.0, self.gpu, &mut b).map_err(explain)?;
        Ok(b)
    }

    /// How far each of our points is moved, in kHz.
    fn offsets(&self) -> Result<Vec<i32>, String> {
        let b = self.control()?;
        Ok(self.ours.iter().map(|i| b[LIST + i * OFFSET.1 + OFFSET.0] as i32).collect())
    }

    /// Somebody bent the curve. A normal clock offset moves all points by the same amount.
    pub fn is_bent(&self) -> Result<bool, String> {
        Ok(bent(&self.offsets()?))
    }

    fn write(&self, offsets: &[i32]) -> Result<(), String> {
        // Everything we do not know in there stays as the driver gave it to us.
        let mut b = self.control()?;
        for (i, khz) in self.ours.iter().zip(offsets) {
            b[LIST + i * OFFSET.1 + OFFSET.0] = *khz as u32;
        }
        if send(self.api, SET, self.gpu, &mut b).is_err() {
            // Some drivers only take one point per call.
            for i in &self.ours {
                let mut one = b.clone();
                one[MASK].fill(0);
                one[1 + i / 32] = 1 << (i % 32);
                send(self.api, SET, self.gpu, &mut one).map_err(explain)?;
            }
        }
        let now = self.offsets()?;
        match now.iter().zip(offsets).all(|(a, b)| (a - b).abs() <= SLACK) {
            true => Ok(()),
            false => Err("the driver took the voltage curve but did not use it".into()),
        }
    }

    /// Turns the undervolt on or off. `core_mhz` is the normal offset for the part below it.
    pub fn set(&self, volt: Volt, core_mhz: i32) -> Result<(), String> {
        let flat = vec![core_mhz * 1000; self.ours.len()];
        let Volt::At { mv, mhz } = volt else { return self.write(&flat) };
        // Without any offset the driver shows the real factory curve.
        self.write(&vec![0; self.ours.len()])?;
        let bend = self
            .points()
            .and_then(|p| bend(&p, core_mhz * 1000, mv, mhz))
            .and_then(|o| self.write(&o));
        if bend.is_err() {
            let _ = self.write(&flat);
        }
        bend
    }

    /// The voltage right now, in millivolts.
    pub fn now_mv(&self) -> Option<u32> {
        let mut b = block(VOLTS.1, 1);
        send(self.api, VOLTS.0, self.gpu, &mut b).ok()?;
        Some(b[10] / 1000).filter(|mv| (300..1600).contains(mv))
    }
}

/// All of these calls take the GPU and one block of numbers.
fn send(api: &Api, id: u32, gpu: Handle, b: &mut [u32]) -> Result<(), i32> {
    ask!(api, id; gpu => Handle, b.as_mut_ptr() => *mut u32)
}

fn bent(offsets: &[i32]) -> bool {
    offsets.iter().any(|o| (o - offsets[0]).abs() > SLACK)
}

/// How far each point has to move, so the GPU runs `mhz` at `mv` and sees no reason
/// to ever take more voltage. A flat line has the same clock everywhere, and the
/// driver always picks the lowest voltage for a clock.
fn bend(points: &[Point], core_khz: i32, mv: u32, mhz: u32) -> Result<Vec<i32>, String> {
    let target = mhz as i32 * 1000;
    let offsets: Vec<i32> = points
        .iter()
        .map(|p| match p.uv >= mv * 1000 {
            true => target - p.khz,
            // Below that the curve must not be higher than the flat part.
            false => core_khz.min(target - p.khz),
        })
        .collect();
    if !points.iter().any(|p| p.uv >= mv * 1000) {
        return Err("this GPU does not know such a high voltage".into());
    }
    if offsets.iter().any(|o| o.abs() > FURTHEST) {
        return Err("this is too far away from the factory curve".into());
    }
    Ok(offsets)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 600 to 1100 mV, about like a laptop chip.
    fn factory() -> Vec<Point> {
        (0..81)
            .map(|i| Point {
                at: i,
                uv: 600_000 + i as u32 * 6_250,
                khz: 1_200_000 + i as i32 * 18_000,
            })
            .collect()
    }

    #[test]
    fn the_curve_is_flat_from_the_picked_voltage_on() {
        let points = factory();
        let o = bend(&points, 200_000, 850, 2250).unwrap();
        let new: Vec<i32> = points.iter().zip(&o).map(|(p, o)| p.khz + o).collect();
        for (p, khz) in points.iter().zip(&new) {
            match p.uv >= 850_000 {
                true => assert_eq!(*khz, 2_250_000, "never more voltage than that"),
                false => assert!(*khz <= 2_250_000 && *khz <= p.khz + 200_000),
            }
        }
        assert!(new.windows(2).all(|w| w[0] <= w[1]), "a curve that goes down confuses the driver");
        assert!(bent(&o));
    }

    #[test]
    fn a_normal_offset_is_not_an_undervolt() {
        assert!(!bent(&[210_000; 80]));
        assert!(!bent(&[210_000, 195_000, 210_000]), "just rounding");
    }

    #[test]
    fn silly_values_are_refused() {
        assert!(bend(&factory(), 0, 1200, 2000).is_err(), "voltage the chip does not know");
        assert!(bend(&factory(), 0, 700, 2900).is_err(), "too far");
    }
}
