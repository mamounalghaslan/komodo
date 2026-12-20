// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  fmtChartTime,
  gpuIndexes,
  gpuValue,
  hasGpuStats,
  historicalRefetchMs,
  statTypeOrder,
  statValue,
} from "./stat-charts.ts";

const record = {
  ts: 0,
  cpu_perc: 12.5,
  mem_used_gb: 2,
  mem_total_gb: 8,
  disk_used_gb: 0,
  disk_total_gb: 0,
  network_ingress_bytes: 100,
  network_egress_bytes: 0,
  load_average: { one: 0.5, five: 0.4, fifteen: 0.3 },
};

test("chart values, never NaN", () => {
  assert.equal(statValue(record, "Cpu"), 12.5);
  assert.equal(statValue(record, "Memory"), 25);
  // A total of 0 plotted NaN on the Server page.
  assert.equal(statValue(record, "Disk"), 0);
  assert.equal(statValue(record, "Network Ingress"), 100);
  assert.equal(statValue(record, "Load Average"), 0.5);
});

const gpu = (index, usage_perc, mem_used_gb) => ({
  index,
  name: "NVIDIA GeForce RTX 4090",
  usage_perc,
  mem_used_gb,
  mem_total_gb: 24,
});

const gpuRecord = {
  ...record,
  gpu_perc: 60,
  gpu_mem_used_gb: 24,
  gpu_mem_total_gb: 48,
  gpus: [gpu(1, 30, 6), gpu(0, 90, 18)],
};

test("gpu chart values", () => {
  assert.equal(statValue(gpuRecord, "Gpu"), 60);
  assert.equal(statValue(gpuRecord, "Gpu Memory"), 50);
  // A record without GPU stats (no GPU, or an older Periphery): 0, never NaN.
  assert.equal(statValue(record, "Gpu"), 0);
  assert.equal(statValue(record, "Gpu Memory"), 0);
  assert.equal(hasGpuStats(gpuRecord), true);
  assert.equal(hasGpuStats(record), false);
  assert.equal(hasGpuStats({ ...record, gpus: [] }), false);
});

test("per gpu chart values", () => {
  assert.deepEqual(gpuIndexes([record, gpuRecord, gpuRecord]), [0, 1]);
  assert.deepEqual(gpuIndexes([record]), []);
  assert.equal(gpuValue(gpuRecord, 0, "Gpu"), 90);
  assert.equal(gpuValue(gpuRecord, 0, "Gpu Memory"), 75);
  assert.equal(gpuValue(gpuRecord, 1, "Gpu Memory"), 25);
  // A gap where the record doesn't have the GPU, not an idle 0 %.
  assert.equal(gpuValue(gpuRecord, 2, "Gpu"), null);
  assert.equal(gpuValue(record, 0, "Gpu"), null);
});

test("gpu charts only with gpu stats", () => {
  assert.deepEqual(statTypeOrder(false), [
    "Load Average",
    "Cpu",
    "Memory",
    "Disk",
    "Network Ingress",
    "Network Egress",
  ]);
  assert.deepEqual(
    statTypeOrder(true).filter((type) => type.startsWith("Gpu")),
    ["Gpu", "Gpu Memory"],
  );
});

test("refetch by granularity", () => {
  assert.equal(historicalRefetchMs("5-sec"), 5_000);
  assert.equal(historicalRefetchMs("15-sec"), 10_000);
  assert.equal(historicalRefetchMs("1-hr"), 15_000);
});

test("time labels by the chart's span", () => {
  process.env.TZ = "UTC";
  const ts = Date.UTC(2026, 9, 8, 13, 5);
  assert.match(fmtChartTime(ts, 60 * 60 * 1000), /01:05|13:05/);
  assert.match(fmtChartTime(ts, 24 * 60 * 60 * 1000), /Oct/);
});
