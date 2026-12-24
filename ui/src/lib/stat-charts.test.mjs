// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  dataRuns,
  deviceSeries,
  fmtChartTime,
  hasGpuStats,
  historicalRefetchMs,
  isLonePoint,
  serverColorIndexes,
  statDevices,
  statTypeName,
  statTypeOrder,
  statValue,
  withGaps,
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

const values = (devices, value) => devices.map((d) => [d.label, d[value]]);

test("each gpu, by index", () => {
  assert.deepEqual(values(statDevices(gpuRecord, "Gpu"), "percent"), [
    ["GPU 0", 90],
    ["GPU 1", 30],
  ]);
  assert.deepEqual(values(statDevices(gpuRecord, "Gpu Memory"), "percent"), [
    ["GPU 0", 75],
    ["GPU 1", 25],
  ]);
  assert.deepEqual(statDevices(record, "Gpu"), []);
  assert.deepEqual(statDevices(undefined, "Gpu"), []);
});

const disk = (mount, used_gb, total_gb) => ({
  mount,
  file_system: "ext4",
  used_gb,
  total_gb,
});

test("each disk, by mount point", () => {
  const stats = { disks: [disk("/data", 81, 100), disk("/", 1, 4)] };
  assert.deepEqual(values(statDevices(stats, "Disk"), "percent"), [
    ["/", 25],
    ["/data", 81],
  ]);
  // A disk without a size is unknown, not NaN.
  const empty = statDevices({ disks: [disk("/", 0, 0)] }, "Disk");
  assert.equal(empty[0].percent, undefined);
});

test("each device has a line, with gaps where a record misses it", () => {
  const records = [
    { ...gpuRecord, ts: 1 },
    // GPU 0 is lost: GPU 1 keeps its own line.
    { ...gpuRecord, ts: 2, gpus: [gpu(1, 40, 6)] },
    // From before the GPU stats.
    { ...record, ts: 3 },
  ];
  const series = deviceSeries(records, "Gpu");
  assert.deepEqual(values(series, "name"), [
    ["GPU 0", "NVIDIA GeForce RTX 4090"],
    ["GPU 1", "NVIDIA GeForce RTX 4090"],
  ]);
  assert.deepEqual(series[0].data, [
    { date: 1, value: 90 },
    { date: 2, value: null },
    { date: 3, value: null },
  ]);
  assert.deepEqual(series[1].data, [
    { date: 1, value: 30 },
    { date: 2, value: 40 },
    { date: 3, value: null },
  ]);
  // In order of their number: GPU 10 is after GPU 2.
  const many = { ...record, gpus: [gpu(10, 1, 1), gpu(2, 1, 1)] };
  assert.deepEqual(
    deviceSeries([many], "Gpu").map(({ label }) => label),
    ["GPU 2", "GPU 10"],
  );
  assert.deepEqual(deviceSeries([record], "Gpu"), []);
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

const MIN = 60_000;
const minutes = (...values) => values.map((value) => value * MIN);

test("an outage splits the records", () => {
  // Minutes 3 to 9 are missing.
  assert.deepEqual(dataRuns(minutes(0, 1, 2, 10, 11), "1-min"), [
    minutes(0, 2),
    minutes(10, 11),
  ]);
  // One missed poll doesn't.
  assert.deepEqual(dataRuns(minutes(0, 1, 3, 4), "1-min"), [minutes(0, 4)]);
  // Nor does a Server polled less often than the chart's granularity.
  assert.deepEqual(dataRuns(minutes(0, 1, 2, 3), "5-sec"), [minutes(0, 3)]);
  assert.deepEqual(dataRuns([], "1-min"), []);
  // Two records alone don't say how often the Server is polled.
  assert.deepEqual(dataRuns(minutes(0, 30), "1-min"), [
    minutes(0, 0),
    minutes(30, 30),
  ]);
});

test("a record without a neighbour is drawn as a dot", () => {
  const points = [5, null, 4, null, 3, 2].map((y) => ({ y }));
  assert.deepEqual(
    points.map((_, i) => isLonePoint(points, i)),
    [true, false, true, false, false, false],
  );
});

test("a row without values breaks the line at an outage", () => {
  const rows = minutes(0, 1, 9, 10).map((date) => ({ date, value: 1 }));
  assert.deepEqual(withGaps(rows, "1-min", 10 * MIN), [
    { date: 0, value: 1 },
    { date: MIN, value: 1 },
    { date: 2 * MIN },
    { date: 9 * MIN, value: 1 },
    { date: 10 * MIN, value: 1 },
  ]);
  // An outage which still goes on: the chart ends now, not with the
  // last record.
  assert.deepEqual(withGaps(rows.slice(0, 2), "1-min", 30 * MIN), [
    { date: 0, value: 1 },
    { date: MIN, value: 1 },
    { date: 2 * MIN },
    { date: 30 * MIN },
  ]);
  assert.deepEqual(withGaps([], "1-min", 0), []);
});

test("a server keeps its colour", () => {
  const all = ["a", "b", "c", "d"];
  const colors = (ids, charted, count = 8) =>
    Object.fromEntries(serverColorIndexes(ids, charted, count));
  assert.deepEqual(colors(all, all), { a: 0, b: 1, c: 2, d: 3 });
  // Whatever the order, and whichever are shown.
  assert.deepEqual(colors(["d", "b", "a", "c"], ["d", "b"]), { b: 1, d: 3 });
  // More Servers than colours: no two charted ones share one.
  assert.deepEqual(colors(all, ["a", "c"], 2), { a: 0, c: 1 });
});

test("chart titles", () => {
  assert.equal(statTypeName("Cpu"), "CPU");
  assert.equal(statTypeName("Gpu Memory"), "GPU Memory");
  assert.equal(statTypeName("Load Average"), "Load Average");
});
