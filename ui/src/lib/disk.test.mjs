// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  changeSelection,
  cleanupResult,
  diskUse,
  errorText,
  fmtBytes,
  fmtDaysAgo,
  groupItems,
  imageText,
  isOutdated,
  lostForGood,
  isStopped,
  missingNote,
  newRunId,
  planCleanup,
  planContainers,
  runs,
  scanError,
  selectedRows,
  withBlockers,
} from "./disk.ts";

const item = (kind, id, more) => ({
  kind,
  id,
  name: id,
  tags: [],
  count: 1,
  bytes: 0,
  blocked_by: [],
  origin: "Unknown",
  ...more,
});

const scan = (server, items) => ({
  _id: { $oid: `scan-${server}` },
  server_id: `id-${server}`,
  server_name: server,
  run_id: "run",
  started_at: 0,
  items,
  notes: [],
});

test("bytes are shown in the unit which fits", () => {
  for (const [bytes, text] of [
    [0, "0"],
    [1, "1 KB"],
    [209715200, "200 MB"],
    [59055800320, "55 GB"],
    // Never "1024 MB".
    [1024 ** 3 - 1, "1 GB"],
    [1.5 * 1024 ** 4, "1.5 TB"],
  ]) {
    assert.equal(fmtBytes(bytes), text);
  }
});

test("the last use is shown in days, then months", () => {
  const now = Date.UTC(2026, 11, 23, 12);
  const ago = (days) => fmtDaysAgo(now - days * 86_400_000, now);
  assert.equal(fmtDaysAgo(undefined, now), "Unknown");
  assert.equal(ago(0.2), "Today");
  assert.equal(ago(1.5), "Yesterday");
  assert.equal(ago(33), "33 days ago");
  assert.equal(ago(158), "5 months ago");
  // A server's clock ahead of this one.
  assert.equal(ago(-1), "Today");
});

test("the stopped containers of a project are one row per server", () => {
  const asr = Array.from({ length: 8 }, (_, i) =>
    item("Container", `asr-${i}`, {
      project: "asr",
      bytes: 10,
      last_used_at: i,
    }),
  );
  const rows = groupItems([scan("h100-01", asr), scan("l40s-01", [asr[0]])]);
  assert.deepEqual(
    rows.map((r) => [r.server_name, r.name, r.count, r.bytes]),
    [
      ["h100-01", "asr", 8, 80],
      ["l40s-01", "asr", 1, 10],
    ],
  );
  assert.equal(rows[0].last_used_at, 7);
  // What a cleanup of the row asks for.
  assert.deepEqual(
    rows[0].items.map(({ id }) => id),
    asr.map(({ id }) => id),
  );
  assert.equal(new Set(rows.map((r) => r.id)).size, 2);
});

test("containers without a project are one row, apart from one named so", () => {
  const rows = groupItems([
    scan("a", [
      item("Container", "x"),
      item("Container", "y"),
      item("Container", "z", { project: "No project" }),
    ]),
  ]);
  assert.deepEqual(
    rows.map((r) => [r.name, r.project, r.count]),
    [
      ["No project", undefined, 2],
      ["No project", "No project", 1],
    ],
  );
  assert.notEqual(rows[0].id, rows[1].id);
});

test("the CI cache volumes are one row", () => {
  const rows = groupItems([
    scan("a", [
      item("CiCache", "runner-1-cache-a", { bytes: 1 }),
      item("CiCache", "runner-1-cache-b", { bytes: 2 }),
      item("BuildCache", "build-cache", {
        name: "Docker build cache",
        count: 142,
        bytes: 4,
      }),
    ]),
  ]);
  assert.deepEqual(
    rows.map((r) => [r.kind, r.name, r.count, r.bytes]),
    [
      ["CiCache", "GitLab CI cache volumes", 2, 3],
      ["BuildCache", "Docker build cache", 142, 4],
    ],
  );
});

test("each image and volume is a row, deleted ones are left out", () => {
  const rows = groupItems([
    scan("a", [
      item("Image", "sha256:1", { name: "nginx:1", project: "web" }),
      item("Image", "sha256:2", { name: "nginx:2", project: "web" }),
      item("Volume", "data"),
      item("Volume", "gone", { deleted_at: 5 }),
    ]),
  ]);
  assert.deepEqual(
    rows.map((r) => r.name),
    ["nginx:1", "nginx:2", "data"],
  );
});

test("an image says where it came from", () => {
  const image = (more) => imageText(item("Image", "a", more));
  assert.equal(
    image({ origin: "Pulled", registry: "docker.io" }),
    "Was pulled from docker.io",
  );
  assert.equal(image({ origin: "Pulled" }), "Was pulled from a registry");
  assert.equal(image({ origin: "Built" }), "Built here, may be the only copy");
  assert.equal(
    image({ origin: "Unknown" }),
    "Origin unknown, may be the only copy",
  );
});

test("what is lost for good is named, and needs typing", () => {
  const harmless = [
    item("Image", "a", { origin: "Pulled" }),
    item("BuildCache", "build-cache"),
    item("CiCache", "runner-1-cache-a"),
  ];
  assert.deepEqual(lostForGood([]), []);
  assert.deepEqual(lostForGood(harmless), []);
  const volume = item("Volume", "v");
  const container = item("Container", "c");
  const built = item("Image", "b", { origin: "Built" });
  for (const [risky, warnings] of [
    [[volume], ["Volumes can't be recovered."]],
    [[container], ["Files saved inside a container are lost for good."]],
    [[built], ["An image here may be the only copy."]],
    [[item("Image", "b")], ["An image here may be the only copy."]],
    [
      [built, container, volume, container],
      [
        "Volumes can't be recovered.",
        "Files saved inside a container are lost for good.",
        "An image here may be the only copy.",
      ],
    ],
  ]) {
    assert.deepEqual(lostForGood([...harmless, ...risky]), warnings);
  }
});

const ids = (items) => items.map(({ id }) => id);

test("selecting an image adds the containers which keep it", () => {
  const items = [
    item("Container", "asr-1"),
    item("Container", "asr-2"),
    item("Container", "other"),
    item("Image", "a", { blocked_by: ["asr-2", "asr-1"] }),
    item("Image", "b", { blocked_by: ["asr-1", "deleted-since"] }),
    // A volume may have any name.
    item("Volume", "asr-1"),
  ];
  const select = (...selected) =>
    withBlockers(
      items.filter(({ id }) => selected.includes(id)),
      items,
    );
  assert.deepEqual(ids(select("a")), ["asr-1", "asr-2", "a"]);
  assert.deepEqual(ids(select("a", "b")), ["asr-1", "asr-2", "a", "b"]);
  assert.deepEqual(ids(select("other")), ["other"]);
  assert.deepEqual(select("a")[0].kind, "Container");
  assert.equal(select("a").length, 3);
  assert.deepEqual(select(), []);
});

test("the servers scanned by one click are one bar, oldest first", () => {
  const point = (run_id, server_id, started_at, bytes) => ({
    run_id,
    server_id,
    started_at,
    bytes,
  });
  assert.deepEqual(
    runs([
      point("late", "a", 200, 5),
      point("early", "b", 101, 2),
      point("early", "a", 100, 1),
      // Without a run each is its own.
      point("", "a", 50, 7),
      point("", "b", 60, 8),
    ]),
    [
      { started_at: 50, bytes: 7, servers: 1 },
      { started_at: 60, bytes: 8, servers: 1 },
      { started_at: 100, bytes: 3, servers: 2 },
      { started_at: 200, bytes: 5, servers: 1 },
    ],
  );
  assert.deepEqual(runs([]), []);
});

// The same Docker ids on two servers, as after cloning a machine.
const twins = () => {
  const items = () => [
    item("Container", "web-1", { project: "web", bytes: 1 }),
    item("Container", "web-2", { project: "web", bytes: 1 }),
    item("Image", "img", { blocked_by: ["web-1", "web-2"], bytes: 10 }),
    item("Image", "part", { blocked_by: ["web-1"], bytes: 20 }),
    item("Volume", "data", { bytes: 100 }),
  ];
  const scans = [scan("a", items()), scan("b", items())];
  const rows = groupItems(scans);
  const row = (server, name) =>
    rows.find((r) => r.server_name === server && r.name === name);
  return { scans, rows, row };
};

test("a cleanup is one request per server, with that server's items", () => {
  const { scans, row } = twins();
  const plan = planCleanup([row("a", "img"), row("b", "data")], scans);
  assert.deepEqual(
    plan.map(({ server_name, scan_id, items, added }) => [
      server_name,
      scan_id,
      ids(items),
      ids(added),
    ]),
    [
      ["a", "scan-a", ["web-1", "web-2", "img"], ["web-1", "web-2"]],
      ["b", "scan-b", ["data"], []],
    ],
  );
  // Selected as well: not only there because of the image.
  const both = planCleanup([row("a", "img"), row("a", "web")], scans);
  assert.deepEqual(ids(both[0].items), ["web-1", "web-2", "img"]);
  assert.deepEqual(both[0].added, []);
  assert.deepEqual(planCleanup([], scans), []);
});

test("a cleanup is outdated once the server has another scan", () => {
  const { scans, row } = twins();
  const plan = planCleanup([row("a", "data")], scans);
  assert.equal(isOutdated(plan, scans), false);
  // Another server's scan changes nothing.
  const other = { ...scans[1], _id: { $oid: "new" } };
  assert.equal(isOutdated(plan, [scans[0], other]), false);
  const again = { ...scans[0], _id: { $oid: "new" } };
  assert.equal(isOutdated(plan, [again, scans[1]]), true);
  // Someone else deleted an item meanwhile.
  const items = scans[0].items.filter(({ id }) => id !== "data");
  assert.equal(isOutdated(plan, [{ ...scans[0], items }]), true);
  assert.equal(isOutdated(plan, []), true);
});

test("a new scan starts with nothing selected", () => {
  const { scans, rows } = twins();
  const again = groupItems([{ ...scans[0], _id: { $oid: "new" } }]);
  const before = new Set(rows.map(({ id }) => id));
  assert.ok(again.every(({ id }) => !before.has(id)));
});

test("rows which go with a selected image show as selected", () => {
  const { scans, rows, row } = twins();
  const shown = (...selected) =>
    Object.keys(
      selectedRows(rows, planCleanup(selected, scans)),
    ).sort();
  assert.deepEqual(
    shown(row("a", "img")),
    [row("a", "img").id, row("a", "web").id].sort(),
  );
  // Only one of the project's containers goes with it.
  assert.deepEqual(shown(row("a", "part")), [row("a", "part").id]);
});

test("rows are selected and deselected as clicked", () => {
  const { scans, rows, row } = twins();
  const img = row("a", "img").id;
  const web = row("a", "web").id;
  const data = row("a", "data").id;
  const twin = row("b", "img").id;
  const show = (selected) =>
    selectedRows(
      rows,
      planCleanup(
        rows.filter(({ id }) => selected[id]),
        scans,
      ),
    );
  const click = (selected, id) => {
    const shown = show(selected);
    const next = { ...shown };
    next[id] ? delete next[id] : (next[id] = true);
    return changeSelection(rows, selected, shown, next);
  };

  let selected = click(click({}, img), data);
  assert.deepEqual(show(selected), { [img]: true, [web]: true, [data]: true });
  // The containers were only selected for the image.
  assert.deepEqual(show(click(selected, img)), { [data]: true });
  // Without them the image can't go either, the other server's can.
  selected = click(click(selected, twin), web);
  assert.deepEqual(Object.keys(selected).sort(), [data, twin].sort());
  // Selected by hand they stay.
  selected = click(click({}, web), img);
  assert.deepEqual(show(click(selected, img)), { [web]: true });
});

const cleanUpdate = (stdout, more) => ({
  success: false,
  logs: [{ stage: "Clean Disk", stdout, stderr: "", ...more }],
});

// The lines are those of Core: its test `the_log_has_the_lines_the_ui_reads`
// has the same ones.
test("the result of a cleanup tells about all but the deleted", () => {
  const result = cleanupResult(
    cleanUpdate(
      [
        "Container a (0 B): deleted",
        "Image b:1, b:2 (1.2 GB): kept, the container x uses it",
        "Volume c (8.4 MB): was already gone",
        "Volume d (8.4 MB): failed, Docker said (409): deleted",
        "Volume e (8.4 MB): unknown, the agent didn't report it. It may be deleted",
        "Build cache, also what was added since the scan (1.0 kB): deleted",
        "Free space before: 500.1 GB, after: 501.2 GB",
      ].join("\n"),
      { stderr: "Not deleted, or not known to be: 3 of 6" },
    ),
  );
  assert.deepEqual(result, {
    deleted: 2,
    others: [
      "Image b:1, b:2: kept, the container x uses it",
      "Volume c: was already gone",
      "Volume d: failed, Docker said (409): deleted",
      "Volume e: unknown, the agent didn't report it. It may be deleted",
    ],
    free: "Free space before: 500.1 GB, after: 501.2 GB",
    errors: [],
  });
});

test("a cleanup which didn't start tells why", () => {
  const { deleted, others, free, errors } = cleanupResult(
    cleanUpdate("", {
      stderr: "Update this server's agent to clean up its disk.",
    }),
  );
  assert.deepEqual([deleted, others, free], [0, [], undefined]);
  assert.deepEqual(errors, [
    "Update this server's agent to clean up its disk.",
  ]);
  // The free space isn't told when the agent can't see the disk.
  assert.equal(
    cleanupResult(cleanUpdate("Free space before: unknown, after: unknown"))
      .free,
    undefined,
  );
});

test("an error is shown as one line of plain text", () => {
  assert.equal(
    errorText(
      '<span style="color: x">ERROR</span>: Failed to ask\n\n<span style="color: y">TRACE</span>:\n\t<span style="color: y">1</span>: no route\n\t<span style="color: y">2</span>: Decoded error message over the wire\n\t<span style="color: y">3</span>: <none> is no tag',
    ),
    "Failed to ask: no route: <none> is no tag",
  );
  assert.equal(errorText("Plain."), "Plain.");
});

test("a scan's Update tells why it failed", () => {
  const log = (stderr, success) => ({
    stage: "Scan Disk",
    stdout: "",
    stderr,
    success,
  });
  assert.equal(
    scanError({ success: true, logs: [log("", true)] }),
    undefined,
  );
  assert.equal(
    scanError({
      success: false,
      logs: [log("a warning", true), log("ERROR: No route.\n\nTRACE:\n\t1: x", false), log("Not stored", false)],
    }),
    "No route.: x. Not stored",
  );
  // Never without a reason.
  assert.equal(scanError({ success: false, logs: [] }), "The scan failed.");
});

test("containers a scan didn't find are told apart from a scan which failed", () => {
  const names = ["db", "web"];
  // Not scanned since the dialog opened.
  assert.deepEqual(missingNote("gpu-1", names, undefined), {
    text: "Not in the last scan of gpu-1, so they can't be deleted yet: db, web",
    canScan: true,
  });
  assert.deepEqual(missingNote("gpu-1", names, {}), {
    text: "The scan of gpu-1 didn't find these, so they can't be deleted: db, web",
    canScan: false,
  });
  // Refused or failed: nothing is known about them, and it can be tried again.
  const error = "Update this server's agent to scan its disk.";
  assert.deepEqual(missingNote("gpu-1", names, { error }), {
    text: "gpu-1 couldn't be scanned, so these can't be deleted yet: db, web",
    error,
    canScan: true,
  });
});

test("how full Docker's disk is counts what was deleted since", () => {
  const measured = {
    ...scan("a", []),
    started_at: 7,
    disk: { mount: "/", used_bytes: 80, total_bytes: 100 },
    totals: { bytes: 20 },
  };
  const point = (server_id, started_at, bytes) => ({
    server_id,
    started_at,
    bytes,
  });
  assert.deepEqual(diskUse(measured, [point("id-a", 7, 20)]), {
    now: 80,
    after: 60,
  });
  // 30 were found, 10 of them are gone.
  assert.deepEqual(
    diskUse(measured, [point("id-a", 6, 99), point("id-a", 7, 30)]),
    { now: 70, after: 50 },
  );
  assert.deepEqual(diskUse(measured, []), { now: 80, after: 60 });
  assert.equal(diskUse({ ...measured, disk: null }, []), undefined);
  const none = { mount: "", used_bytes: 0, total_bytes: 0 };
  assert.equal(diskUse({ ...measured, disk: none }, []), undefined);
});

test("the id of a run is a random UUID", () => {
  const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
  assert.match(newRunId(), uuid);
  assert.notEqual(newRunId(), newRunId());
});

test("only containers which neither run nor will are stopped", () => {
  const states = ["exited", "dead", "created", "running", "paused"];
  assert.deepEqual(states.filter(isStopped), ["exited", "dead", "created"]);
  assert.equal(isStopped("restarting"), false);
  assert.equal(isStopped(""), false);
});

test("containers are deleted by id, as the last scan has them", () => {
  const { scans } = twins();
  const container = (server_id, id) => ({ server_id, id, name: id });
  const { plan, missing } = planContainers(
    [
      container("id-a", "web-2"),
      // Created again since the scan, or its server was never scanned.
      container("id-a", "web-9"),
      container("id-c", "web-1"),
      container("id-c", undefined),
    ],
    scans,
  );
  assert.deepEqual(
    plan.map(({ scan_id, items, added }) => [scan_id, ids(items), added]),
    [["scan-a", ["web-2"], []]],
  );
  assert.deepEqual(
    missing.map(({ server_id, name }) => [server_id, name]),
    [
      ["id-a", "web-9"],
      ["id-c", "web-1"],
      ["id-c", undefined],
    ],
  );
});
