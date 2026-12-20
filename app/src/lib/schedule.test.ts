import { describe, expect, it } from "vitest";
import { formatLocalTime, parseFutureLocalTime } from "./schedule";

describe("geplanter Downloadstart", () => {
  const local = "2030-01-02T03:04";
  const seconds = new Date(2030, 0, 2, 3, 4).getTime() / 1000;

  it("verwendet die lokale Zeitzone", () => {
    expect(parseFutureLocalTime(local, seconds - 1)).toBe(seconds);
    expect(formatLocalTime(seconds)).toBe(local);
  });

  it("lehnt vergangene und syntaktisch ungültige Termine ab", () => {
    expect(parseFutureLocalTime(local, seconds)).toBeNull();
    expect(parseFutureLocalTime("2030-02-31T02:25", 0)).toBeNull();
    expect(parseFutureLocalTime("2030-01-02", 0)).toBeNull();
    expect(parseFutureLocalTime("", 0)).toBeNull();
  });
});
