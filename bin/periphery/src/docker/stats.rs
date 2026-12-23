//! What each container uses, as `docker stats` tells it.

use std::{sync::Arc, time::Duration};

use anyhow::Context;
use async_timing_util::wait_until_timelength;
use bollard::{
  models::{ContainerCpuStats, ContainerStatsResponse},
  query_parameters::{ListContainersOptions, StatsOptions},
};
use futures_util::{StreamExt as _, future::join_all};
use komodo_client::entities::docker::container::ContainerStats;

use crate::{
  config::periphery_config,
  state::{container_stats, docker_client},
};

use super::{DockerClient, url_path_name};

/// How long Docker has to answer. It measures the CPU for a second or
/// two.
const TIME_LIMIT: Duration = Duration::from_secs(10);

pub fn spawn_polling_thread() {
  tokio::spawn(async move {
    let polling_rate = periphery_config()
      .container_stats_polling_rate
      .to_string()
      .parse()
      .expect("invalid stats polling rate");
    update_container_stats().await;
    loop {
      let _ts = wait_until_timelength(polling_rate, 200).await;
      update_container_stats().await;
    }
  });
}

async fn update_container_stats() {
  let client = docker_client().load();
  // Without a Docker there is nothing to measure. Logged at startup.
  let Some(client) = client.iter().next() else {
    return;
  };
  match client.all_container_stats().await {
    Ok(stats) => {
      container_stats().store(Arc::new(
        stats.into_iter().map(|s| (s.name.clone(), s)).collect(),
      ));
    }
    Err(e) => {
      error!("Failed to refresh container stats cache | {e:#}");
    }
  }
}

impl DockerClient {
  pub async fn container_stats(
    &self,
    name: &str,
  ) -> anyhow::Result<ContainerStats> {
    let options = StatsOptions {
      stream: false,
      // Two measurements, for how busy the CPU is in between.
      one_shot: false,
    };
    let name = url_path_name("container", name)?;
    let mut stats = Box::pin(self.docker.stats(name, Some(options)));
    let stats = tokio::time::timeout(TIME_LIMIT, stats.next())
      .await
      .context("Docker didn't answer in time")?
      .context("No stats found for container")??;
    Ok(convert_stats(name, stats))
  }

  /// Of the running containers. One which is gone, or doesn't answer,
  /// is left out.
  async fn all_container_stats(
    &self,
  ) -> anyhow::Result<Vec<ContainerStats>> {
    let running =
      self.docker.list_containers(None::<ListContainersOptions>);
    let running =
      tokio::time::timeout(TIME_LIMIT, running)
        .await
        .context("Docker didn't list the containers in time")??;
    let stats = running
      .into_iter()
      .filter_map(|container| container.names?.pop())
      .map(|name| async move {
        let name = name.replace('/', "");
        self
          .container_stats(&name)
          .await
          .inspect_err(|e| debug!("No stats of {name} | {e:#}"))
          .ok()
      });
    Ok(join_all(stats).await.into_iter().flatten().collect())
  }
}

/// The numbers and their format are those of `docker stats`.
fn convert_stats(
  name: &str,
  stats: ContainerStatsResponse,
) -> ContainerStats {
  let memory = stats.memory_stats.unwrap_or_default();
  let used = memory.usage.unwrap_or_default();
  // Without the cached files, which go when the memory is needed.
  let cached = memory.stats.unwrap_or_default();
  let used = ["total_inactive_file", "inactive_file"]
    .iter()
    .find_map(|key| cached.get(*key))
    .filter(|cached| **cached < used)
    .map_or(used, |cached| used - cached);
  let limit = memory.limit.unwrap_or_default();
  let mem_perc = if limit == 0 {
    0.0
  } else {
    used as f64 / limit as f64 * 100.0
  };

  let (received, sent) = stats
    .networks
    .unwrap_or_default()
    .into_values()
    .fold((0, 0), |(received, sent), network| {
      (
        received + network.rx_bytes.unwrap_or_default(),
        sent + network.tx_bytes.unwrap_or_default(),
      )
    });

  let disk = stats
    .blkio_stats
    .and_then(|stats| stats.io_service_bytes_recursive)
    .unwrap_or_default();
  let on_disk = |operation: &str| {
    disk
      .iter()
      .filter(|entry| {
        entry
          .op
          .as_deref()
          .is_some_and(|op| op.eq_ignore_ascii_case(operation))
      })
      .filter_map(|entry| entry.value)
      .sum()
  };

  let cpu_perc = cpu_percentage(
    &stats.precpu_stats.unwrap_or_default(),
    &stats.cpu_stats.unwrap_or_default(),
  );
  let pids = stats
    .pids_stats
    .and_then(|pids| pids.current)
    .unwrap_or_default();

  ContainerStats {
    name: name.to_string(),
    cpu_perc: format!("{cpu_perc:.2}%"),
    mem_perc: format!("{mem_perc:.2}%"),
    mem_usage: format!(
      "{} / {}",
      binary_size(used),
      binary_size(limit)
    ),
    net_io: format!(
      "{} / {}",
      decimal_size(received),
      decimal_size(sent)
    ),
    block_io: format!(
      "{} / {}",
      decimal_size(on_disk("read")),
      decimal_size(on_disk("write"))
    ),
    pids: pids.to_string(),
  }
}

/// Of one core: a container which keeps two busy is at 200%.
fn cpu_percentage(
  before: &ContainerCpuStats,
  now: &ContainerCpuStats,
) -> f64 {
  let used = |stats: &ContainerCpuStats| {
    let usage = stats.cpu_usage.as_ref();
    usage.and_then(|u| u.total_usage).unwrap_or_default() as f64
  };
  let passed = |stats: &ContainerCpuStats| {
    stats.system_cpu_usage.unwrap_or_default() as f64
  };
  let used = used(now) - used(before);
  let passed = passed(now) - passed(before);
  if used <= 0.0 || passed <= 0.0 {
    return 0.0;
  }
  let cores = now
    .online_cpus
    .filter(|cores| *cores > 0)
    .map(|cores| cores as usize)
    .or_else(|| {
      Some(now.cpu_usage.as_ref()?.percpu_usage.as_ref()?.len())
    })
    .unwrap_or_default();
  used / passed * cores as f64 * 100.0
}

/// Eg. `12.35MiB`.
fn binary_size(bytes: u64) -> String {
  size(bytes, 1024.0, ["B", "KiB", "MiB", "GiB", "TiB", "PiB"], 4)
}

/// Eg. `1.23MB`.
fn decimal_size(bytes: u64) -> String {
  size(bytes, 1000.0, ["B", "kB", "MB", "GB", "TB", "PB"], 3)
}

/// The size in the largest unit it fills, with up to `digits` digits.
fn size(
  bytes: u64,
  base: f64,
  units: [&str; 6],
  digits: usize,
) -> String {
  let mut size = bytes as f64;
  let mut unit = 0;
  while size >= base && unit < units.len() - 1 {
    size /= base;
    unit += 1;
  }
  let whole = (size as u64).to_string().len();
  let decimals = digits.saturating_sub(whole);
  let mut size = format!("{size:.decimals$}");
  if size.contains('.') {
    size.truncate(
      size.trim_end_matches('0').trim_end_matches('.').len(),
    );
  }
  format!("{size}{}", units[unit])
}

#[cfg(test)]
mod tests {
  use serde_json::{Value, json};

  use super::*;

  fn converted(stats: Value) -> ContainerStats {
    convert_stats("web", serde_json::from_value(stats).unwrap())
  }

  #[test]
  fn sizes_are_those_of_docker_stats() {
    for (bytes, binary, decimal) in [
      (0, "0B", "0B"),
      (946, "946B", "946B"),
      (1_000, "1000B", "1kB"),
      (1_536, "1.5KiB", "1.54kB"),
      (12_950_000, "12.35MiB", "12.9MB"),
      (134_939_426_816, "125.7GiB", "135GB"),
    ] {
      assert_eq!(binary_size(bytes), binary);
      assert_eq!(decimal_size(bytes), decimal);
    }
  }

  #[test]
  fn the_stats_of_docker_are_read() {
    let stats = converted(json!({
      "id": "4f6c1a2b3c4d", "name": "/web",
      "read": "2026-12-23T10:00:01Z", "preread": "2026-12-23T10:00:00Z",
      "pids_stats": { "current": 12, "limit": 18446744073709551615_u64 },
      "blkio_stats": {
        "io_service_bytes_recursive": [
          { "major": 8, "minor": 0, "op": "read", "value": 1_000_000 },
          { "major": 8, "minor": 16, "op": "read", "value": 500_000 },
          { "major": 8, "minor": 0, "op": "write", "value": 4_096 },
        ],
        "io_serviced_recursive": null,
      },
      "cpu_stats": {
        "cpu_usage": { "total_usage": 3_000_000_000_u64 },
        "system_cpu_usage": 108_000_000_000_u64, "online_cpus": 8,
      },
      "precpu_stats": {
        "cpu_usage": { "total_usage": 1_500_000_000_u64 },
        "system_cpu_usage": 100_000_000_000_u64, "online_cpus": 8,
      },
      "memory_stats": {
        "usage": 157_286_400, "limit": 1_073_741_824,
        "stats": { "inactive_file": 52_428_800, "anon": 1 },
      },
      "networks": {
        "eth0": { "rx_bytes": 1_200, "tx_bytes": 300 },
        "eth1": { "rx_bytes": 800, "tx_bytes": 0 },
      },
    }));
    assert_eq!(
      stats,
      ContainerStats {
        name: String::from("web"),
        cpu_perc: String::from("150.00%"),
        mem_perc: String::from("9.77%"),
        mem_usage: String::from("100MiB / 1GiB"),
        net_io: String::from("2kB / 300B"),
        block_io: String::from("1.5MB / 4.1kB"),
        pids: String::from("12"),
      }
    );
  }

  /// As Podman 6.2 answers: parts are null, the disk's operations
  /// (when it lists them) have a capital, and what is cached isn't
  /// told.
  #[test]
  fn the_stats_of_podman_are_read() {
    let podman = converted(json!({
      "read": "2026-12-23T11:36:20.51436581Z",
      "preread": "2026-12-23T11:36:15.513541Z",
      "pids_stats": { "current": 1 },
      "blkio_stats": {
        "io_service_bytes_recursive": [
          { "major": 0, "minor": 0, "op": "Read", "value": 2_000 },
          { "major": 0, "minor": 0, "op": "Write", "value": 0 },
        ],
        "io_serviced_recursive": null, "io_queue_recursive": null,
        "sectors_recursive": null,
      },
      "num_procs": 0,
      "storage_stats": {},
      "cpu_stats": {
        "cpu_usage": {
          "total_usage": 516_740_000,
          "usage_in_kernelmode": 516_343_000,
          "usage_in_usermode": 397_000,
        },
        "system_cpu_usage": 686_287_580_000_000_u64,
        "online_cpus": 24, "cpu": 0,
        "throttling_data": {
          "periods": 0, "throttled_periods": 0, "throttled_time": 0,
        },
      },
      "precpu_stats": {
        "cpu_usage": { "total_usage": 16_740_000 },
        "system_cpu_usage": 686_237_580_000_000_u64,
        "cpu": 0.538800236306969,
      },
      "memory_stats": {
        "usage": 1_388_544, "limit": 67_062_308_864_u64,
      },
      "name": "web", "Id": "6b4edb249b2d",
      "networks": null,
    }));
    assert_eq!(podman.cpu_perc, "24.00%");
    assert_eq!(podman.mem_usage, "1.324MiB / 62.46GiB");
    assert_eq!(podman.mem_perc, "0.00%");
    assert_eq!(podman.block_io, "2kB / 0B");
    assert_eq!(podman.net_io, "0B / 0B");
    assert_eq!(podman.pids, "1");
  }

  /// A container which isn't running has no numbers.
  #[test]
  fn a_container_without_numbers_is_at_zero() {
    let stopped = converted(json!({
      "name": "/web", "cpu_stats": {}, "memory_stats": {},
    }));
    assert_eq!(stopped.cpu_perc, "0.00%");
    assert_eq!(stopped.mem_usage, "0B / 0B");
  }
}
