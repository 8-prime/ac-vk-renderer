//! Sums up the times of many frames.

use std::fmt;
use std::time::Duration;

use acvk_renderer::{Counts, Statistics, Work};

/// The frames of one camera with one setting.
#[derive(Default)]
pub struct Run {
    /// Milliseconds for each frame, by pass.
    passes: Vec<(&'static str, Vec<f64>)>,
    /// How often shaders ran in all frames, by pass, if that was counted.
    work: Vec<(&'static str, Work)>,
    /// Milliseconds for each frame.
    totals: Vec<f64>,
    camera: Sums,
    shadows: Sums,
    /// To record and submit all frames.
    pub cpu: Duration,
    /// For all frames, with waiting.
    pub wall: Duration,
}

#[derive(Default)]
struct Sums {
    draws: u64,
    triangles: u64,
    outside: u64,
    hidden: u64,
}

impl Sums {
    fn add(&mut self, counts: &Counts) {
        self.draws += u64::from(counts.draws);
        self.triangles += u64::from(counts.triangles);
        self.outside += u64::from(counts.outside);
        self.hidden += u64::from(counts.hidden);
    }
}

/// What to say about the times of one pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub mean: f64,
    /// 95 of 100 frames are faster.
    pub slow: f64,
    pub worst: f64,
}

impl Summary {
    fn new(times: &[f64]) -> Self {
        let mut sorted = times.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |share: f64| {
            let last = sorted.len().saturating_sub(1);
            let index = (last as f64 * share).round() as usize;
            sorted.get(index).copied().unwrap_or(f64::NAN)
        };
        Self {
            mean: times.iter().sum::<f64>() / times.len() as f64,
            slow: at(0.95),
            worst: at(1.0),
        }
    }
}

impl Run {
    /// Adds one frame.
    pub fn add(&mut self, times: Vec<(&'static str, f64)>, statistics: &Statistics) {
        self.totals.push(times.iter().map(|(_, time)| time).sum());
        for (name, time) in times {
            match self.passes.iter_mut().find(|(known, _)| *known == name) {
                Some((_, all)) => all.push(time),
                None => self.passes.push((name, vec![time])),
            }
        }
        self.camera.add(&statistics.camera);
        statistics.shadows.iter().for_each(|s| self.shadows.add(s));
    }

    pub fn add_work(&mut self, passes: Vec<(&'static str, Work)>) {
        for (name, work) in passes {
            match self.work.iter_mut().find(|(known, _)| *known == name) {
                Some((_, sum)) => {
                    sum.vertices += work.vertices;
                    sum.fragments += work.fragments;
                    sum.compute += work.compute;
                }
                None => self.work.push((name, work)),
            }
        }
    }

    pub fn total(&self) -> Summary {
        Summary::new(&self.totals)
    }
}

impl fmt::Display for Run {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        writeln!(f, "GPU, ms    {:>8} {:>8} {:>8}", "mean", "95 %", "worst")?;
        let total = ("total", &self.totals);
        let passes = self.passes.iter().map(|(name, times)| (*name, times));
        for (name, times) in passes.chain([total]) {
            let Summary { mean, slow, worst } = Summary::new(times);
            writeln!(f, "{name:<10} {mean:>8.3} {slow:>8.3} {worst:>8.3}")?;
        }
        let frames = self.totals.len().max(1);
        if !self.work.is_empty() {
            let name = "thousands";
            writeln!(
                f,
                "{name:<16} {:>8} {:>9} {:>8}",
                "vertices", "fragments", "compute"
            )?;
        }
        for (name, work) in &self.work {
            let mean = |sum: u64| sum as f64 / 1e3 / frames as f64;
            let (vertices, fragments) = (mean(work.vertices), mean(work.fragments));
            let compute = mean(work.compute);
            writeln!(
                f,
                "{name:<16} {vertices:>8.0} {fragments:>9.0} {compute:>8.0}"
            )?;
        }
        let cpu = self.cpu.as_secs_f64() * 1e3 / frames as f64;
        let rate = frames as f64 / self.wall.as_secs_f64();
        writeln!(f, "CPU {cpu:.3} ms per frame, {rate:.0} frames per second")?;
        for (name, sums) in [("camera", &self.camera), ("shadows", &self.shadows)] {
            let mean = |sum: u64| sum / frames as u64;
            writeln!(
                f,
                "{name}: {} draws, {} triangles, {} meshes outside, {} hidden",
                mean(sums.draws),
                mean(sums.triangles),
                mean(sums.outside),
                mean(sums.hidden),
            )?;
        }
        Ok(())
    }
}

/// One line for each run.
pub fn compare(runs: &[(String, Summary)]) -> String {
    let width = runs.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    let mut text = format!("{:width$} {:>8} {:>8}\n", "", "mean", "95 %");
    for (name, Summary { mean, slow, .. }) in runs {
        text += &format!("{name:width$} {mean:>8.3} {slow:>8.3}\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_summed_up() {
        let mut run = Run::default();
        let statistics = Statistics {
            camera: Counts {
                draws: 7,
                ..Default::default()
            },
            ..Default::default()
        };
        for i in 0..=100 {
            run.add(vec![("a", f64::from(i)), ("b", 1.)], &statistics);
        }
        let expected = Summary {
            mean: 51.,
            slow: 96.,
            worst: 101.,
        };
        assert_eq!(run.total(), expected);
        run.wall = Duration::from_secs(1);
        let text = run.to_string();
        assert!(
            text.contains("a            50.000   95.000  100.000"),
            "{text}"
        );
        assert!(text.contains("101 frames per second"), "{text}");
        assert!(text.contains("camera: 7 draws"), "{text}");
    }
}
