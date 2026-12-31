//! How busy the PC is: processor, graphics card, memory, and the drive with Windows on it.
//!
//! Windows only counts how long things have been busy since the start. How busy they are now is the difference between
//! two readings. Windows never tells when it changes, so somebody has to ask, and only while it is on the screen.

use crate::disks::{self, Disk};
use std::time::Instant;
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTERINFO, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_QUERYSTATISTICS,
    D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_NODE, D3DKMTCloseAdapter, D3DKMTEnumAdapters2,
    D3DKMTQueryStatistics,
};
use windows::Win32::Foundation::{FILETIME, LUID};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

/// Graphics cards that are looked at. Every PC also has one or two that exist only in software.
const MOST_CARDS: usize = 16;
/// Parts of one card that are looked at. Real ones have up to about 30.
const MOST_ENGINES: u32 = 64;
/// Engines that have never run are asked only in every so many readings. A real card takes a quarter of a millisecond
/// for each, and most of its engines are never used.
const ALL_EVERY: u32 = 15;

/// What Windows had counted at one moment. What it did not say is `None`, or missing.
#[derive(Clone, Debug)]
pub struct Reading {
    cpu: Option<Cpu>,
    engines: Vec<Engine>,
    memory: Option<f32>,
    disk: Option<Disk>,
    /// How many readings ago every engine was asked.
    since_all: u32,
}

/// All processors together, in 100 ns.
#[derive(Clone, Copy, Debug)]
struct Cpu {
    idle: u64,
    /// With `idle`.
    total: u64,
}

/// One part of a graphics card, such as 3D or video decoding.
#[derive(Clone, Copy, Debug)]
struct Engine {
    card: (u32, i32),
    number: u32,
    /// In 100 ns.
    busy: i64,
    /// When it was asked. Asking the next one takes long enough to matter.
    at: Instant,
}

/// In bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    pub used: u64,
    pub total: u64,
}

/// Each from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub cpu: Option<f32>,
    /// The busiest part of the busiest card, as in Task Manager.
    pub gpu: Option<f32>,
    pub memory: Option<f32>,
    /// How full the drive with Windows is.
    pub disk: Option<f32>,
}

/// For a worker: the graphics driver takes some milliseconds to answer, and much longer while it restarts.
pub fn read() -> Reading {
    reading(None)
}

/// The reading after `before`, which costs less: an engine that had never run is not asked every time. One that
/// starts for the first time shows half a minute late at most.
pub fn next(before: &Reading) -> Reading {
    reading(Some(before))
}

fn reading(before: Option<&Reading>) -> Reading {
    let since_all = before.map_or(0, |b| (b.since_all + 1) % ALL_EVERY);
    Reading {
        cpu: cpu(),
        engines: engines(before.filter(|_| since_all != 0).map_or(&[], |b| &b.engines)),
        memory: memory().map(|m| m.used as f32 / m.total as f32),
        disk: disks::system(),
        since_all,
    }
}

/// What is known of an engine that need not be asked now: it had never run.
fn idle(known: &[Engine], card: (u32, i32), number: u32) -> Option<Engine> {
    known.iter().find(|e| (e.card, e.number) == (card, number) && e.busy == 0).copied()
}

impl Reading {
    /// The load now. For the processor and graphics card, it is the average since `before`.
    pub fn since(&self, before: Option<&Reading>) -> Load {
        let disk = self.disk.as_ref().filter(|d| d.total > 0);
        Load {
            cpu: before.and_then(|b| cpu_load(b.cpu?, self.cpu?)),
            gpu: before.and_then(|b| gpu_load(&b.engines, &self.engines)),
            memory: self.memory,
            disk: disk.map(|d| 1.0 - d.free.min(d.total) as f32 / d.total as f32),
        }
    }
}

fn cpu_load(before: Cpu, now: Cpu) -> Option<f32> {
    let total = now.total.checked_sub(before.total).filter(|t| *t > 0)?;
    let idle = now.idle.saturating_sub(before.idle).min(total);
    Some(1.0 - idle as f32 / total as f32)
}

/// An engine that is not in both readings does not count: its card has just come or gone.
fn gpu_load(before: &[Engine], now: &[Engine]) -> Option<f32> {
    let busy = now.iter().filter_map(|n| {
        let b = before.iter().find(|b| (b.card, b.number) == (n.card, n.number))?;
        let seconds = n.at.saturating_duration_since(b.at).as_secs_f32();
        (seconds > 0.0).then(|| n.busy.saturating_sub(b.busy) as f32 / 1e7 / seconds)
    });
    busy.max_by(f32::total_cmp).map(|b| b.clamp(0.0, 1.0))
}

fn cpu() -> Option<Cpu> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // The kernel's time includes the idle time.
    Some(Cpu { idle: ticks(idle), total: ticks(kernel).saturating_add(ticks(user)) })
}

/// Only the memory, which takes no time.
pub fn memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    let total = status.ullTotalPhys;
    (total > 0).then(|| Memory { used: total.saturating_sub(status.ullAvailPhys), total })
}

/// Asks the graphics kernel itself. The performance counters say the same, but load far more into the program.
/// Engines that are in `known` and had never run are taken from there.
fn engines(known: &[Engine]) -> Vec<Engine> {
    let mut cards = [D3DKMT_ADAPTERINFO::default(); MOST_CARDS];
    let mut list = D3DKMT_ENUMADAPTERS2 { NumAdapters: MOST_CARDS as u32, pAdapters: cards.as_mut_ptr() };
    if unsafe { D3DKMTEnumAdapters2(&mut list) }.is_err() {
        return Vec::new();
    }
    let mut engines = Vec::new();
    for card in cards.iter().take(list.NumAdapters as usize) {
        let luid = card.AdapterLuid;
        let id = (luid.LowPart, luid.HighPart);
        for number in 0..engine_count(luid).unwrap_or(0).min(MOST_ENGINES) {
            if let Some(same) = idle(known, id, number) {
                engines.push(same);
            } else if let Some(busy) = busy(luid, number) {
                engines.push(Engine { card: id, number, busy, at: Instant::now() });
            }
        }
        // Listing them has opened them.
        let _ = unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: card.hAdapter }) };
    }
    engines
}

fn engine_count(card: LUID) -> Option<u32> {
    // Plain numbers, for which zero is fine.
    let mut query: D3DKMT_QUERYSTATISTICS = unsafe { std::mem::zeroed() };
    (query.Type, query.AdapterLuid) = (D3DKMT_QUERYSTATISTICS_ADAPTER, card);
    ask(&mut query)?;
    Some(unsafe { query.QueryResult.AdapterInformation.NodeCount })
}

fn busy(card: LUID, number: u32) -> Option<i64> {
    let mut query: D3DKMT_QUERYSTATISTICS = unsafe { std::mem::zeroed() };
    (query.Type, query.AdapterLuid) = (D3DKMT_QUERYSTATISTICS_NODE, card);
    query.Anonymous.QueryNode.NodeId = number;
    ask(&mut query)?;
    Some(unsafe { query.QueryResult.NodeInformation.GlobalInformation.RunningTime })
}

/// The answer is written into the question, although the declaration has it as read-only.
fn ask(query: &mut D3DKMT_QUERYSTATISTICS) -> Option<()> {
    unsafe { D3DKMTQueryStatistics(&raw mut *query) }.is_ok().then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn engine(card: u32, number: u32, busy: i64, at: Instant) -> Engine {
        Engine { card: (card, 0), number, busy, at }
    }

    #[test]
    fn the_processor_is_busy_when_it_is_not_idle() {
        let load = |idle, total| cpu_load(Cpu { idle: 100, total: 1000 }, Cpu { idle, total });
        assert_eq!(load(175, 1100), Some(0.25));
        assert_eq!(load(200, 1100), Some(0.0));
        assert_eq!(load(100, 1100), Some(1.0));
        // No time has passed, or the numbers make no sense.
        assert_eq!(load(100, 1000), None);
        assert_eq!(load(100, 900), None);
        assert_eq!(load(500, 1100), Some(0.0));
    }

    #[test]
    fn the_busiest_engine_counts() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let before = [engine(1, 0, 0, start), engine(1, 1, 50, start), engine(2, 0, 0, start)];
        let now =
            |ms| [engine(1, 0, 5_000_000, after(ms)), engine(1, 1, 50, after(ms)), engine(2, 0, 10_000_000, after(ms))];
        assert_eq!(gpu_load(&before, &now(2000)), Some(0.5));
        assert_eq!(gpu_load(&before, &now(500)), Some(1.0));
        assert_eq!(gpu_load(&before, &now(0)), None);
    }

    #[test]
    fn a_new_card_does_not_count_yet() {
        let start = Instant::now();
        let later = start + Duration::from_secs(1);
        let new = [engine(3, 0, 90_000_000, start)];
        assert_eq!(gpu_load(&[engine(1, 0, 0, start)], &new), None);
        assert_eq!(gpu_load(&[], &[]), None);
        // It started counting again.
        assert_eq!(gpu_load(&new, &[engine(3, 0, 0, later)]), Some(0.0));
    }

    #[test]
    fn only_engines_that_never_ran_are_left_out() {
        let start = Instant::now();
        let known = [engine(1, 0, 0, start), engine(1, 1, 50, start)];
        assert_eq!(idle(&known, (1, 0), 0).map(|e| e.busy), Some(0));
        assert!(idle(&known, (1, 0), 1).is_none(), "it has run, so it is asked");
        assert!(idle(&known, (1, 0), 2).is_none(), "a new engine");
        assert!(idle(&known, (2, 0), 0).is_none(), "a new card");
        assert!(idle(&[], (1, 0), 0).is_none());
        // One that was left out counts as soon as it was asked again, over the time since it was last asked.
        let later = start + Duration::from_secs(30);
        assert_eq!(gpu_load(&known, &[engine(1, 0, 150_000_000, later), engine(1, 1, 50, later)]), Some(0.5));
        assert_eq!(gpu_load(&known, &known), None, "nothing was asked, so no time has passed");
    }

    #[test]
    fn every_engine_is_asked_now_and_then() {
        let mut reading = read();
        let all = reading.engines.len();
        let mut rounds = Vec::new();
        for _ in 0..ALL_EVERY * 2 {
            reading = next(&reading);
            assert_eq!(reading.engines.len(), all, "those that were not asked are still there");
            rounds.push(reading.since_all);
        }
        assert_eq!(rounds.iter().filter(|r| **r == 0).count(), 2);
        assert_eq!(rounds.iter().max(), Some(&(ALL_EVERY - 1)));
    }

    #[test]
    fn reads_this_pc() {
        let before = read();
        std::thread::sleep(Duration::from_millis(100));
        let now = read();
        let first = before.since(None);
        assert_eq!((first.cpu, first.gpu), (None, None));
        let load = now.since(Some(&before));
        for part in [load.cpu, load.memory, load.disk] {
            assert!(part.is_some_and(|p| (0.0..=1.0).contains(&p)), "{load:?}");
        }
        // Not every machine has a graphics card.
        assert!(load.gpu.is_none_or(|p| (0.0..=1.0).contains(&p)), "{load:?}");
    }
}
