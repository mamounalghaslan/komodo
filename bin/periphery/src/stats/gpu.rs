//! The GPUs of the host. NVIDIA only, for now.

use std::{
  collections::BTreeSet,
  sync::{Arc, Mutex},
  time::{Duration, Instant},
};

use komodo_client::entities::stats::SingleGpuUsage;
use nvml_wrapper::{
  Device, Nvml, enum_wrappers::device::TemperatureSensor,
  error::NvmlError,
};

use super::BYTES_PER_GB;

/// How long until NVML is tried again, after it failed to load
/// (no NVIDIA driver on the host) or stopped answering (eg. the
/// driver was updated under it: every call fails until it is reloaded).
const NVML_RETRY: Duration = Duration::from_secs(60);

/// The GPU stats are dropped once they are this many polls old.
const STALE_AFTER_POLLS: u32 = 3;

/// The usage of the host's GPUs, as last polled.
///
/// Read from NVML, the library the NVIDIA driver ships
/// (`libnvidia-ml.so.1`, what `nvidia-smi` reads), loaded at runtime:
/// a host without it has no GPU stats, and nothing else changes. The
/// Periphery container sees it (and the GPUs) only when it is given
/// them, through the NVIDIA Container Toolkit (`--gpus all`).
///
/// Polled by a thread of its own, at the stats polling rate. The stats
/// loop only copies the last answer out: an NVML call blocks, and on
/// a GPU in trouble it can block for a long time. Called from the
/// stats loop (which holds the stats lock) it would freeze CPU /
/// memory / disk with it, exactly while the host is in trouble.
#[derive(Clone, Default)]
pub struct GpuStats {
  latest: Arc<Mutex<Option<Polled>>>,
  /// How old the last answer may be.
  max_age: Duration,
}

/// The GPUs, and when they were polled.
struct Polled {
  gpus: Vec<SingleGpuUsage>,
  at: Instant,
}

impl GpuStats {
  /// Starts polling the GPUs every `polling_rate`.
  pub fn spawn(polling_rate: Duration) -> GpuStats {
    let stats = GpuStats {
      latest: Default::default(),
      max_age: polling_rate * STALE_AFTER_POLLS,
    };
    let latest = stats.latest.clone();
    let spawned = std::thread::Builder::new()
      .name(String::from("gpu-stats"))
      .spawn(move || poll(polling_rate, &latest));
    if let Err(e) = spawned {
      warn!("Failed to start the GPU stats thread | {e:#}");
    }
    stats
  }

  /// The GPUs as last polled. Empty without one, and when the last
  /// poll is too old (NVML hangs): the GPUs then drop out of the
  /// stats rather than repeat their last usage.
  pub fn gpus(&self) -> Vec<SingleGpuUsage> {
    let latest =
      self.latest.lock().unwrap_or_else(|e| e.into_inner());
    match latest.as_ref() {
      Some(polled) if polled.at.elapsed() <= self.max_age => {
        polled.gpus.clone()
      }
      _ => Vec::new(),
    }
  }
}

/// The polling thread: keeps `latest` up to date.
fn poll(polling_rate: Duration, latest: &Mutex<Option<Polled>>) {
  let mut nvml = None;
  // Each is logged when it starts, not on every poll.
  let mut unavailable = false;
  // The GPUs (by index) which couldn't be read at the last poll.
  let mut unreadable = BTreeSet::new();
  loop {
    if nvml.is_none() {
      match Nvml::init() {
        Ok(loaded) => {
          info!(
            "GPU stats enabled | NVIDIA GPUs: {}",
            loaded.device_count().unwrap_or_default()
          );
          unavailable = false;
          nvml = Some(loaded);
        }
        Err(e) if !unavailable => {
          if no_driver_library(&e) {
            // Expected on a host without an NVIDIA GPU.
            debug!(
              "GPU stats unavailable | no NVIDIA driver library (NVML) | {e}"
            );
          } else {
            warn!(
              "GPU stats unavailable | the NVIDIA driver library (NVML) failed to start, retrying every {}s | {e}",
              NVML_RETRY.as_secs()
            );
          }
          unavailable = true;
        }
        Err(_) => {}
      }
    }
    let gpus = match nvml.as_ref().map(read_gpus) {
      Some(Ok(read)) => {
        log_unreadable(&mut unreadable, &read.unreadable);
        read.gpus
      }
      Some(Err(e)) => {
        warn!(
          "Failed to read GPU stats, retrying in {}s | {e}",
          NVML_RETRY.as_secs()
        );
        // Dropping it shuts NVML down, the next poll loads it again.
        nvml = None;
        unavailable = true;
        unreadable.clear();
        Vec::new()
      }
      None => Vec::new(),
    };
    *latest.lock().unwrap_or_else(|e| e.into_inner()) =
      Some(Polled {
        gpus,
        at: Instant::now(),
      });
    std::thread::sleep(if nvml.is_some() {
      polling_rate
    } else {
      NVML_RETRY
    });
  }
}

/// Whether NVML failed to load because the host doesn't have it: no
/// NVIDIA driver, or a container which wasn't given the GPUs. Any
/// other failure is of a host which has the driver, where the missing
/// GPU stats need a reason in the log: the driver isn't loaded, or it
/// was updated and no longer matches the loaded one (until a reboot).
fn no_driver_library(e: &NvmlError) -> bool {
  matches!(e, NvmlError::LibloadingError(_))
}

/// Logs the GPUs which stopped / started answering since the last
/// poll: on a host with several, one dropping out of the stats (the
/// others are still answered) is otherwise easy to miss.
fn log_unreadable(
  before: &mut BTreeSet<u32>,
  now: &[(u32, NvmlError)],
) {
  for (index, e) in now {
    if !before.contains(index) {
      warn!(
        "Failed to read GPU {index}, it is left out of the stats | {e}"
      );
    }
  }
  let now = now.iter().map(|(index, _)| *index).collect();
  for index in before.difference(&now) {
    info!("GPU {index} is read again");
  }
  *before = now;
}

/// What is read of a GPU, as NVML reports it. A trait for the tests:
/// NVML only answers on a host with the driver and its GPUs.
trait GpuDevice {
  fn name(&self) -> Result<String, NvmlError>;
  /// (used, total) memory in bytes.
  fn memory_bytes(&self) -> Result<(u64, u64), NvmlError>;
  /// The usage in percent: how much of the
  /// last sample period the GPU was busy.
  fn usage_perc(&self) -> Result<u32, NvmlError>;
  /// The temperature in °C.
  fn temperature_c(&self) -> Result<u32, NvmlError>;
  /// The power draw in milliwatts.
  fn power_mw(&self) -> Result<u32, NvmlError>;
}

impl GpuDevice for Device<'_> {
  fn name(&self) -> Result<String, NvmlError> {
    Device::name(self)
  }

  fn memory_bytes(&self) -> Result<(u64, u64), NvmlError> {
    let memory = self.memory_info()?;
    Ok((memory.used, memory.total))
  }

  fn usage_perc(&self) -> Result<u32, NvmlError> {
    Ok(self.utilization_rates()?.gpu)
  }

  fn temperature_c(&self) -> Result<u32, NvmlError> {
    self.temperature(TemperatureSensor::Gpu)
  }

  fn power_mw(&self) -> Result<u32, NvmlError> {
    self.power_usage()
  }
}

/// The GPUs of a poll.
struct GpuReadings {
  /// The usage of each GPU which could be read.
  gpus: Vec<SingleGpuUsage>,
  /// The GPUs (by index) which couldn't, and why.
  unreadable: Vec<(u32, NvmlError)>,
}

/// The usage of every GPU. Fails when NVML itself does (the GPUs can't
/// be counted).
fn read_gpus(nvml: &Nvml) -> Result<GpuReadings, NvmlError> {
  let count = nvml.device_count()?;
  Ok(read_devices(count, |index| nvml.device_by_index(index)))
}

/// The usage of each of the `count` GPUs, numbered as NVML does. A
/// GPU which can't be read (eg. it fell off the bus) is left out: the
/// others are still answered, under their own index.
fn read_devices<D: GpuDevice>(
  count: u32,
  device: impl Fn(u32) -> Result<D, NvmlError>,
) -> GpuReadings {
  let mut read = GpuReadings {
    gpus: Vec::with_capacity(count as usize),
    unreadable: Vec::new(),
  };
  for index in 0..count {
    match device(index).and_then(|device| read_gpu(index, &device)) {
      Ok(gpu) => read.gpus.push(gpu),
      Err(e) => read.unreadable.push((index, e)),
    }
  }
  read
}

/// The usage of one GPU. Its name and memory are required. What a GPU
/// may not report (the usage on some virtual GPUs, the temperature
/// and power draw on some laptop and passed through GPUs) is left
/// out.
fn read_gpu(
  index: u32,
  device: &impl GpuDevice,
) -> Result<SingleGpuUsage, NvmlError> {
  let (mem_used_bytes, mem_total_bytes) = device.memory_bytes()?;
  Ok(gpu_usage(
    index,
    device.name()?,
    device.usage_perc().unwrap_or_default(),
    mem_used_bytes,
    mem_total_bytes,
    device.temperature_c().ok(),
    device.power_mw().ok(),
  ))
}

/// The usage of a GPU from what NVML reports: the usage in
/// percent, the memory in bytes, the temperature in °C and the power
/// draw in milliwatts.
fn gpu_usage(
  index: u32,
  name: String,
  usage_perc: u32,
  mem_used_bytes: u64,
  mem_total_bytes: u64,
  temperature_c: Option<u32>,
  power_mw: Option<u32>,
) -> SingleGpuUsage {
  SingleGpuUsage {
    index,
    name,
    usage_perc: usage_perc as f32,
    mem_used_gb: mem_used_bytes as f64 / BYTES_PER_GB,
    mem_total_gb: mem_total_bytes as f64 / BYTES_PER_GB,
    temperature_c: temperature_c.map(|c| c as f32),
    power_w: power_mw.map(|mw| mw as f32 / 1000.0),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn nvml_units_are_converted() {
    let gpu = gpu_usage(
      1,
      String::from("NVIDIA GeForce RTX 4090"),
      87,
      6 * 1024 * 1024 * 1024,
      24 * 1024 * 1024 * 1024,
      Some(71),
      Some(312_500),
    );
    assert_eq!(gpu.index, 1);
    assert_eq!(gpu.name, "NVIDIA GeForce RTX 4090");
    assert_eq!(gpu.usage_perc, 87.0);
    assert_eq!(gpu.mem_used_gb, 6.0);
    assert_eq!(gpu.mem_total_gb, 24.0);
    assert_eq!(gpu.temperature_c, Some(71.0));
    assert_eq!(gpu.power_w, Some(312.5));

    // What the GPU doesn't report stays unknown, not 0.
    let gpu = gpu_usage(0, String::new(), 0, 0, 0, None, None);
    assert_eq!(gpu.temperature_c, None);
    assert_eq!(gpu.power_w, None);
  }

  fn polled(age: Duration) -> GpuStats {
    GpuStats {
      latest: Arc::new(Mutex::new(Some(Polled {
        gpus: vec![SingleGpuUsage::default()],
        at: Instant::now() - age,
      }))),
      max_age: Duration::from_secs(15),
    }
  }

  /// A hung NVML stops the polls: the GPUs drop out of the stats
  /// instead of repeating their last usage forever.
  #[test]
  fn stale_gpu_stats_are_dropped() {
    assert_eq!(polled(Duration::from_secs(5)).gpus().len(), 1);
    assert!(polled(Duration::from_secs(60)).gpus().is_empty());
    // Never polled (no thread): no GPUs.
    assert!(GpuStats::default().gpus().is_empty());
  }

  /// A GPU as NVML answers for it. `None`: it doesn't report that.
  struct FakeGpu {
    usage_perc: Option<u32>,
    mem_used_gb: u64,
    temperature_c: Option<u32>,
    power_mw: Option<u32>,
  }

  const GB: u64 = 1024 * 1024 * 1024;

  impl GpuDevice for &FakeGpu {
    fn name(&self) -> Result<String, NvmlError> {
      Ok(String::from("NVIDIA RTX A6000"))
    }
    fn memory_bytes(&self) -> Result<(u64, u64), NvmlError> {
      Ok((self.mem_used_gb * GB, 48 * GB))
    }
    fn usage_perc(&self) -> Result<u32, NvmlError> {
      self.usage_perc.ok_or(NvmlError::NotSupported)
    }
    fn temperature_c(&self) -> Result<u32, NvmlError> {
      self.temperature_c.ok_or(NvmlError::NotSupported)
    }
    fn power_mw(&self) -> Result<u32, NvmlError> {
      self.power_mw.ok_or(NvmlError::NotSupported)
    }
  }

  fn fake_gpu(usage_perc: u32, mem_used_gb: u64) -> FakeGpu {
    FakeGpu {
      usage_perc: Some(usage_perc),
      mem_used_gb,
      temperature_c: Some(60),
      power_mw: Some(200_000),
    }
  }

  /// A host with several GPUs: each is answered under its own index,
  /// with its own usage.
  #[test]
  fn every_gpu_is_read() {
    let host = [
      fake_gpu(90, 40),
      fake_gpu(10, 2),
      fake_gpu(55, 24),
      fake_gpu(0, 0),
    ];
    let read = read_devices(4, |index| Ok(&host[index as usize]));
    assert!(read.unreadable.is_empty());
    let read = read
      .gpus
      .iter()
      .map(|gpu| (gpu.index, gpu.usage_perc, gpu.mem_used_gb))
      .collect::<Vec<_>>();
    assert_eq!(
      read,
      [
        (0, 90.0, 40.0),
        (1, 10.0, 2.0),
        (2, 55.0, 24.0),
        (3, 0.0, 0.0)
      ]
    );
  }

  /// One GPU of several fell off the bus: the others are still
  /// answered, and keep their index (GPU 2 doesn't become GPU 1, which
  /// would continue the lost GPU's line on the charts).
  #[test]
  fn a_lost_gpu_leaves_the_others() {
    let host = [fake_gpu(90, 40), fake_gpu(10, 2), fake_gpu(55, 24)];
    let read = read_devices(3, |index| {
      if index == 1 {
        Err(NvmlError::GpuLost)
      } else {
        Ok(&host[index as usize])
      }
    });
    let indexes =
      read.gpus.iter().map(|gpu| gpu.index).collect::<Vec<_>>();
    assert_eq!(indexes, [0, 2]);
    assert_eq!(read.gpus[1].usage_perc, 55.0);
    assert_eq!(read.unreadable.len(), 1);
    assert_eq!(read.unreadable[0].0, 1);
    assert!(matches!(read.unreadable[0].1, NvmlError::GpuLost));
  }

  /// A GPU which doesn't report its usage, temperature or power
  /// draw is still answered, with its memory.
  #[test]
  fn a_gpu_may_report_only_its_memory() {
    let gpu = FakeGpu {
      usage_perc: None,
      mem_used_gb: 12,
      temperature_c: None,
      power_mw: None,
    };
    let read = read_devices(1, |_| Ok(&gpu));
    assert!(read.unreadable.is_empty());
    assert_eq!(read.gpus[0].mem_used_gb, 12.0);
    assert_eq!(read.gpus[0].mem_total_gb, 48.0);
    assert_eq!(read.gpus[0].usage_perc, 0.0);
    assert_eq!(read.gpus[0].temperature_c, None);
    assert_eq!(read.gpus[0].power_w, None);
  }

  /// The GPUs which drop out of the stats are tracked between polls
  /// (each change is logged once, not on every poll).
  #[test]
  fn unreadable_gpus_are_tracked_between_polls() {
    let mut unreadable = BTreeSet::new();
    log_unreadable(&mut unreadable, &[(1, NvmlError::GpuLost)]);
    assert_eq!(unreadable, BTreeSet::from([1]));
    log_unreadable(
      &mut unreadable,
      &[(1, NvmlError::GpuLost), (3, NvmlError::Unknown)],
    );
    assert_eq!(unreadable, BTreeSet::from([1, 3]));
    log_unreadable(&mut unreadable, &[]);
    assert!(unreadable.is_empty());
  }

  /// A host without the driver library is told apart from one where
  /// it fails to start: only the second is worth a warning.
  #[test]
  fn a_missing_driver_library_is_not_a_failure() {
    let missing = Nvml::builder()
      .lib_path("/nonexistent/libnvidia-ml.so.1".as_ref())
      .init();
    let Err(e) = missing else {
      panic!("loaded a library which doesn't exist");
    };
    assert!(no_driver_library(&e), "{e:?}");
    assert!(!no_driver_library(&NvmlError::DriverNotLoaded));
    assert!(!no_driver_library(&NvmlError::LibRmVersionMismatch));
    assert!(!no_driver_library(&NvmlError::NoPermission));
  }

  /// Against the real driver, where there is one (nothing to check
  /// on a host without an NVIDIA GPU, eg. CI): every readable GPU is
  /// answered with a name, its memory, and a usage that is a
  /// percentage.
  #[test]
  fn reads_the_host_gpus() {
    let Ok(nvml) = Nvml::init() else {
      return;
    };
    let read = read_gpus(&nvml).unwrap();
    assert_eq!(
      (read.gpus.len() + read.unreadable.len()) as u32,
      nvml.device_count().unwrap()
    );
    for gpu in read.gpus {
      println!("{gpu:?}");
      assert!(!gpu.name.is_empty(), "{gpu:?}");
      assert!(gpu.mem_total_gb > 0.0, "{gpu:?}");
      assert!(gpu.mem_used_gb <= gpu.mem_total_gb, "{gpu:?}");
      assert!((0.0..=100.0).contains(&gpu.usage_perc), "{gpu:?}");
    }
  }
}
