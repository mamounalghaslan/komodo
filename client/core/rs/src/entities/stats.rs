use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::{I64, Timelength};

/// System information of a server
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SystemInformation {
  /// The system name
  pub name: Option<String>,
  /// The system long os version
  pub os: Option<String>,
  /// System's kernel version
  pub kernel: Option<String>,
  /// Physical core count
  pub core_count: Option<u32>,
  /// Logical core count.
  pub logical_core_count: Option<u32>,
  /// System hostname based off DNS
  pub host_name: Option<String>,
  /// The CPU's brand
  #[serde(default)]
  pub cpu_brand: String,
  /// CPU architecture (eg. x86_64, aarch64, arm64)
  #[serde(default)]
  pub cpu_arch: String,
}

/// System stats stored on the database.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
  feature = "mongo",
  derive(mongo_indexed::derive::MongoIndexed)
)]
#[cfg_attr(feature = "mongo", collection_name(Stats))]
// The stats history of a Server, by time.
#[cfg_attr(feature = "mongo", doc_index({ "sid": 1, "ts": -1 }))]
pub struct SystemStatsRecord {
  /// Unix timestamp in milliseconds
  #[cfg_attr(feature = "mongo", index)]
  pub ts: I64,
  /// Server id
  // Queried with the time, by the `{sid, ts}` index.
  pub sid: String,
  // basic stats
  /// Cpu usage percentage
  pub cpu_perc: f32,
  /// Load average (1m, 5m, 15m)
  #[serde(default)]
  pub load_average: SystemLoadAverage,
  /// Memory used in GB
  pub mem_used_gb: f64,
  /// Total memory in GB
  pub mem_total_gb: f64,
  /// [2.3.0+]
  /// Reclaimable page cache + buffers in GB.
  #[serde(default)]
  pub mem_buff_cache_gb: f64,
  /// [2.3.0+]
  /// ZFS ARC cache in GB. 0 when ZFS is not present.
  #[serde(default)]
  pub mem_zfs_arc_gb: f64,
  /// [2.3.0+]
  /// Total swap in GB.
  #[serde(default)]
  pub swap_total_gb: f64,
  /// [2.3.0+]
  /// Used swap in GB.
  #[serde(default)]
  pub swap_used_gb: f64,
  /// Disk used in GB
  pub disk_used_gb: f64,
  /// Total disk size in GB
  pub disk_total_gb: f64,
  /// Breakdown of individual disks, including their usage, total size, and mount point
  pub disks: Vec<SingleDiskUsage>,
  /// Total network ingress in bytes
  #[serde(default)]
  pub network_ingress_bytes: f64,
  /// Total network egress in bytes
  #[serde(default)]
  pub network_egress_bytes: f64,
  // /// Network usage by interface name (ingress, egress in bytes)
  // #[serde(default)]
  // pub network_usage_interface: Vec<SingleNetworkInterfaceUsage>, // interface -> (ingress, egress)
  /// GPU usage percentage, averaged over the GPUs. 0 without a GPU.
  #[serde(default)]
  pub gpu_perc: f32,
  /// GPU memory used in GB, of all GPUs combined.
  #[serde(default)]
  pub gpu_mem_used_gb: f64,
  /// Total GPU memory in GB, of all GPUs combined.
  #[serde(default)]
  pub gpu_mem_total_gb: f64,
  /// Breakdown of individual GPUs. Empty without a GPU.
  #[serde(default)]
  pub gpus: Vec<SingleGpuUsage>,
}

/// Realtime system stats data.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SystemStats {
  /// Cpu usage percentage
  pub cpu_perc: f32,
  ///  Load average (1m, 5m, 15m)
  #[serde(default)]
  pub load_average: SystemLoadAverage,
  /// [1.15.9+]
  /// Free memory in GB.
  /// This is really the 'Free' memory, not the 'Available' memory.
  /// It may be different than mem_total_gb - mem_used_gb.
  #[serde(default)]
  pub mem_free_gb: f64,
  /// Used memory in GB. 'Total' - 'Available' (not free) memory,
  /// with the (reclaimable) ZFS ARC cache subtracted out.
  pub mem_used_gb: f64,
  /// Total memory in GB
  pub mem_total_gb: f64,
  /// [2.3.0+]
  /// Reclaimable page cache + buffers in GB.
  #[serde(default)]
  pub mem_buff_cache_gb: f64,
  /// [2.3.0+]
  /// ZFS ARC cache in GB. 0 when ZFS is not present.
  #[serde(default)]
  pub mem_zfs_arc_gb: f64,
  /// [2.3.0+]
  /// Total swap in GB.
  #[serde(default)]
  pub swap_total_gb: f64,
  /// [2.3.0+]
  /// Used swap in GB.
  #[serde(default)]
  pub swap_used_gb: f64,
  /// Breakdown of individual disks, ie their usages, sizes, and mount points
  pub disks: Vec<SingleDiskUsage>,
  /// Network ingress usage in MB
  #[serde(default)]
  pub network_ingress_bytes: f64,
  /// Network egress usage in MB
  #[serde(default)]
  pub network_egress_bytes: f64,
  // /// Network usage by interface name (ingress, egress in bytes)
  // #[serde(default)]
  // pub network_usage_interface: Vec<SingleNetworkInterfaceUsage>, // interface -> (ingress, egress)
  /// Breakdown of individual GPUs, ie their usage, memory,
  /// temperature and power draw. Empty without a (supported) GPU.
  /// Currently NVIDIA only.
  #[serde(default)]
  pub gpus: Vec<SingleGpuUsage>,
  // metadata
  /// The rate the system stats are being polled from the system
  pub polling_rate: Timelength,
  /// Unix timestamp in milliseconds when stats were last polled
  pub refresh_ts: I64,
  /// Unix timestamp in milliseconds when disk list was last refreshed
  pub refresh_list_ts: I64,
}

/// Realtime minimal system stats data
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct MinimalSystemStats {
  /// Cpu usage percentage
  pub cpu_perc: f32,
  ///  Load average (1m, 5m, 15m)
  pub load_average: SystemLoadAverage,
  /// This is really the 'Free' memory, not the 'Available' memory.
  /// It may be different than mem_total_gb - mem_used_gb.
  pub mem_free_gb: f64,
  /// Used memory in GB. 'Total' - 'Available' (not free) memory,
  /// with the (reclaimable) ZFS ARC cache subtracted out.
  pub mem_used_gb: f64,
  /// Total memory in GB
  pub mem_total_gb: f64,
  /// Reclaimable page cache + buffers in GB.
  pub mem_buff_cache_gb: f64,
  /// ZFS ARC cache in GB. 0 when ZFS is not present.
  pub mem_zfs_arc_gb: f64,
  /// Total swap in GB.
  pub swap_total_gb: f64,
  /// Used swap in GB.
  pub swap_used_gb: f64,
  /// Total size of all disks combined in GB
  pub disk_total_gb: f64,
  /// Used portion of all disks combined in GB
  pub disk_used_gb: f64,
  /// Breakdown of individual disks
  #[serde(default)]
  pub disks: Vec<SingleDiskUsage>,
  /// Network ingress usage in MB
  pub network_ingress_bytes: f64,
  /// Network egress usage in MB
  pub network_egress_bytes: f64,
  /// The number of GPUs. The GPU stats below are 0 without one.
  #[serde(default)]
  pub gpu_count: u32,
  /// GPU usage percentage, averaged over the GPUs.
  #[serde(default)]
  pub gpu_perc: f32,
  /// GPU memory used in GB, of all GPUs combined.
  #[serde(default)]
  pub gpu_mem_used_gb: f64,
  /// Total GPU memory in GB, of all GPUs combined.
  #[serde(default)]
  pub gpu_mem_total_gb: f64,
  /// Breakdown of individual GPUs. Empty without a GPU.
  #[serde(default)]
  pub gpus: Vec<SingleGpuUsage>,
  /// The rate the system stats are being polled from the system
  pub polling_rate: Timelength,
  /// Unix timestamp in milliseconds when stats were last polled
  pub refresh_ts: I64,
  /// Unix timestamp in milliseconds when disk list was last refreshed
  pub refresh_list_ts: I64,
}

impl From<&SystemStats> for MinimalSystemStats {
  fn from(value: &SystemStats) -> Self {
    let disks = sum_disk_usage(&value.disks);
    let gpus = sum_gpu_usage(&value.gpus);
    Self {
      cpu_perc: value.cpu_perc,
      load_average: value.load_average,
      mem_free_gb: value.mem_free_gb,
      mem_used_gb: value.mem_used_gb,
      mem_total_gb: value.mem_total_gb,
      mem_buff_cache_gb: value.mem_buff_cache_gb,
      mem_zfs_arc_gb: value.mem_zfs_arc_gb,
      swap_total_gb: value.swap_total_gb,
      swap_used_gb: value.swap_used_gb,
      disk_total_gb: disks.total_gb,
      disk_used_gb: disks.used_gb,
      disks: value.disks.clone(),
      network_ingress_bytes: value.network_ingress_bytes,
      network_egress_bytes: value.network_egress_bytes,
      gpu_count: gpus.count,
      gpu_perc: gpus.usage_perc,
      gpu_mem_used_gb: gpus.mem_used_gb,
      gpu_mem_total_gb: gpus.mem_total_gb,
      gpus: value.gpus.clone(),
      polling_rate: value.polling_rate,
      refresh_ts: value.refresh_ts,
      refresh_list_ts: value.refresh_list_ts,
    }
  }
}

/// Info for a single disk mounted on the system.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SingleDiskUsage {
  /// The mount point of the disk
  #[cfg_attr(feature = "utoipa", schema(value_type = String))]
  pub mount: PathBuf,
  /// Detected file system
  pub file_system: String,
  /// Used portion of the disk in GB
  pub used_gb: f64,
  /// Total size of the disk in GB
  pub total_gb: f64,
}

/// Info for network interface usage.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SingleNetworkInterfaceUsage {
  /// The network interface name
  pub name: String,
  /// The ingress in bytes
  pub ingress_bytes: f64,
  /// The egress in bytes
  pub egress_bytes: f64,
}

pub fn sum_disk_usage(disks: &[SingleDiskUsage]) -> TotalDiskUsage {
  disks
    .iter()
    .fold(TotalDiskUsage::default(), |mut total, disk| {
      total.used_gb += disk.used_gb;
      total.total_gb += disk.total_gb;
      total
    })
}

/// Info for the all system disks combined.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct TotalDiskUsage {
  /// Used portion in GB
  pub used_gb: f64,
  /// Total size in GB
  pub total_gb: f64,
}

/// Info for a single GPU on the system.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SingleGpuUsage {
  /// The index of the GPU, as its driver numbers it.
  pub index: u32,
  /// The name of the GPU, eg. `NVIDIA GeForce RTX 4090`.
  pub name: String,
  /// GPU usage percentage: how much of the last
  /// sample period the GPU was busy.
  pub usage_perc: f32,
  /// Used GPU memory in GB
  pub mem_used_gb: f64,
  /// Total GPU memory in GB
  pub mem_total_gb: f64,
  /// GPU temperature in degrees Celsius, if the GPU reports it.
  pub temperature_c: Option<f32>,
  /// Power draw in watts, if the GPU reports it.
  pub power_w: Option<f32>,
}

pub fn sum_gpu_usage(gpus: &[SingleGpuUsage]) -> TotalGpuUsage {
  let mut total =
    gpus
      .iter()
      .fold(TotalGpuUsage::default(), |mut total, gpu| {
        total.count += 1;
        total.usage_perc += gpu.usage_perc;
        total.mem_used_gb += gpu.mem_used_gb;
        total.mem_total_gb += gpu.mem_total_gb;
        total
      });
  if total.count > 0 {
    total.usage_perc /= total.count as f32;
  }
  total
}

/// Info for all the system GPUs combined.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct TotalGpuUsage {
  /// The number of GPUs
  pub count: u32,
  /// Usage percentage, averaged over the GPUs
  pub usage_perc: f32,
  /// Used GPU memory in GB
  pub mem_used_gb: f64,
  /// Total GPU memory in GB
  pub mem_total_gb: f64,
}

/// Information about a process on the system.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SystemProcess {
  /// The process PID
  pub pid: u32,
  /// The process name
  pub name: String,
  /// The path to the process executable
  #[serde(default)]
  pub exe: String,
  /// The command used to start the process
  pub cmd: Vec<String>,
  /// The time the process was started
  #[serde(default)]
  pub start_time: f64,
  /// The cpu usage percentage of the process.
  /// This is in core-percentage, eg 100% is 1 full core, and
  /// an 8 core machine would max at 800%.
  pub cpu_perc: f32,
  /// The memory usage of the process in MB
  pub mem_mb: f64,
  /// Process disk read in KB/s
  pub disk_read_kb: f64,
  /// Process disk write in KB/s
  pub disk_write_kb: f64,
}

#[typeshare]
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SystemLoadAverage {
  /// 1m load average
  pub one: f64,
  /// 5m load average
  pub five: f64,
  /// 15m load average
  pub fifteen: f64,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn disk(used_gb: f64, total_gb: f64) -> SingleDiskUsage {
    SingleDiskUsage {
      mount: PathBuf::from("/"),
      file_system: String::from("ext4"),
      used_gb,
      total_gb,
    }
  }

  #[test]
  fn minimal_stats_sum_the_disks() {
    let stats = SystemStats {
      disks: vec![disk(1.5, 10.0), disk(2.0, 20.0)],
      ..Default::default()
    };
    let minimal = MinimalSystemStats::from(&stats);
    assert_eq!(minimal.disk_used_gb, 3.5);
    assert_eq!(minimal.disk_total_gb, 30.0);
    // And each is still listed.
    assert_eq!(minimal.disks.len(), 2);
    assert_eq!(minimal.disks[1].used_gb, 2.0);
  }

  fn gpu(usage_perc: f32, mem_used_gb: f64) -> SingleGpuUsage {
    SingleGpuUsage {
      usage_perc,
      mem_used_gb,
      mem_total_gb: 24.0,
      ..Default::default()
    }
  }

  #[test]
  fn minimal_stats_combine_the_gpus() {
    let stats = SystemStats {
      gpus: vec![gpu(90.0, 20.0), gpu(30.0, 4.0)],
      ..Default::default()
    };
    let minimal = MinimalSystemStats::from(&stats);
    assert_eq!(minimal.gpu_count, 2);
    // Usage is averaged, memory is summed.
    assert_eq!(minimal.gpu_perc, 60.0);
    assert_eq!(minimal.gpu_mem_used_gb, 24.0);
    assert_eq!(minimal.gpu_mem_total_gb, 48.0);
    // And each is still listed.
    assert_eq!(minimal.gpus.len(), 2);
    assert_eq!(minimal.gpus[1].usage_perc, 30.0);
  }

  /// No GPU is all zeros, never a NaN from averaging nothing.
  #[test]
  fn no_gpus_combine_to_zero() {
    let minimal = MinimalSystemStats::from(&SystemStats::default());
    assert_eq!(minimal.gpu_count, 0);
    assert_eq!(minimal.gpu_perc, 0.0);
    assert_eq!(minimal.gpu_mem_total_gb, 0.0);
  }

  /// Stats from a Periphery / records from before GPU stats
  /// have none of the GPU fields.
  #[test]
  fn stats_without_gpu_fields_deserialize() {
    let stats: SystemStats =
      serde_json::from_value(serde_json::json!({
        "cpu_perc": 1.0,
        "mem_used_gb": 1.0,
        "mem_total_gb": 2.0,
        "disks": [],
        "polling_rate": "5-sec",
        "refresh_ts": 0,
        "refresh_list_ts": 0,
      }))
      .unwrap();
    assert!(stats.gpus.is_empty());
    let record: SystemStatsRecord =
      serde_json::from_value(serde_json::json!({
        "ts": 0,
        "sid": "server",
        "cpu_perc": 1.0,
        "mem_used_gb": 1.0,
        "mem_total_gb": 2.0,
        "disk_used_gb": 1.0,
        "disk_total_gb": 2.0,
        "disks": [],
      }))
      .unwrap();
    assert!(record.gpus.is_empty());
    assert_eq!(record.gpu_mem_total_gb, 0.0);
  }
}
