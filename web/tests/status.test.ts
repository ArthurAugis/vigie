import assert from "node:assert/strict";
import { test } from "node:test";
import { arrange, place, step } from "../src/admin/layout.ts";
import { availability, during, lastDays, split } from "../src/timeline.ts";

process.env.TZ = "Europe/Paris";
const at = (text: string) => new Date(text).getTime() / 1000;
const outage = (started_at: number, resolved_at: number | null) => ({ title: null, started_at, resolved_at });
const slice = { from: 0, to: 100 };

test("availability merges overlapping outages and ignores what is outside", () => {
  assert.equal(availability([], 0, slice, 100), 1);
  assert.equal(availability([outage(20, 40), outage(10, 30)], 0, slice, 100), 0.7);
  assert.equal(availability([outage(10, 40), outage(20, 30)], 0, slice, 100), 0.7);
  assert.equal(availability([outage(-50, 25), outage(90, null)], 0, slice, 500), 0.65);
  assert.equal(availability([outage(60, null)], 50, slice, 70), 0.5);
});

test("nothing is known before the monitoring or in the future", () => {
  assert.equal(availability([], 100, slice, 500), null);
  assert.equal(availability([], 0, { from: 100, to: 200 }, 100), null);
});

test("days start at local midnight, also when the clocks change", () => {
  const days = lastDays(3, 90, at("2026-10-26T12:00:00+01:00"));
  assert.deepEqual(
    days.map((day) => (day.to - day.from) / 3600),
    [24, 25, 24],
  );
  assert.equal(days[1]!.from, at("2026-10-25T00:00:00+02:00"));
  assert.equal(split(days[1]!).length, 25);
  assert.equal(split(split(days[1]!)[0]!).length, 60);
});

test("a long period is made of slices of several days, which split into days", () => {
  const now = at("2026-12-22T12:00:00+01:00");
  const slices = lastDays(365, 90, now);
  assert.equal(slices.length, 73);
  assert.equal(slices.at(-1)!.to, at("2026-12-23T00:00:00+01:00"));
  assert.equal(slices[0]!.from, at("2025-12-23T00:00:00+01:00"));
  assert.equal(split(slices[0]!).length, 5);
  assert.equal(lastDays(7, 90, now).length, 7);
  assert.equal(lastDays(100, 90, now).length, 50);
});

test("outages of a slice come from the oldest", () => {
  const found = during([outage(90, null), outage(10, 20), outage(200, 300)], slice, 400);
  assert.deepEqual(
    found.map((o) => o.started_at),
    [10, 90],
  );
});

test("services move inside a category and between them", () => {
  const groups = [
    { name: "A", services: ["a", "b", "c"] },
    { name: "", services: ["d"] },
  ];
  const order = (result: typeof groups) => result.map((group) => group.services.join("")).join("|");
  assert.equal(order(step(groups, "a", 1)), "bac|d");
  assert.equal(order(step(groups, "b", 1)), "acb|d");
  assert.equal(order(step(groups, "c", -1)), "acb|d");
  assert.equal(order(step(groups, "c", 1)), "ab|cd");
  assert.equal(order(step(groups, "d", -1)), "abcd|");
  assert.equal(order(step(groups, "d", 1)), "abc|d");
  assert.equal(order(step(groups, "a", -1)), "abc|d");
  assert.equal(order(place(groups, "d", 0, "b")), "adbc|");
  assert.equal(order(place(groups, "a", 0, "a")), "abc|d");
  assert.equal(order(arrange(groups, ["a", "d", "e"])), "a|de");
});
