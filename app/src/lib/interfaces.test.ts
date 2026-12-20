import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dropsProtection, InterfaceProbe, probeHint, savedStatus, SEARCHING, type ProbeState } from "./interfaces";
import type { NetInterface } from "./types";

const VPN: NetInterface = { name: "Mullvad", ips: ["10.0.0.2"] };

function setup() {
  const calls: { ok: (l: NetInterface[]) => void; fail: (e: unknown) => void }[] = [];
  let state: ProbeState = SEARCHING;
  const probe = new InterfaceProbe(
    () => new Promise((ok, fail) => calls.push({ ok, fail })),
    (s) => (state = s),
  );
  return { calls, probe, state: () => state };
}
const turn = () => vi.advanceTimersByTimeAsync(0);

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

describe("InterfaceProbe", () => {
  it("fragt nie mehrfach gleichzeitig", async () => {
    const { calls, probe } = setup();
    probe.poll();
    probe.poll();
    probe.retry();
    expect(calls).toHaveLength(1);
    calls[0].ok([VPN]);
    await turn();
    probe.poll();
    expect(calls).toHaveLength(2);
  });

  it("ohne Antwort kommt nach 3 s ein Hinweis, eine späte Antwort zählt trotzdem", async () => {
    const { calls, probe, state } = setup();
    probe.poll();
    expect(probeHint(state())).toEqual({ text: "Adapter werden gesucht …", retry: false });
    await vi.advanceTimersByTimeAsync(3000);
    expect(state().phase).toBe("slow");
    expect(probeHint(state())?.retry).toBe(true);
    probe.retry();
    expect(state().phase).toBe("searching");
    await vi.advanceTimersByTimeAsync(3000);
    expect(state().phase).toBe("slow");
    calls[0].ok([VPN]);
    await turn();
    expect(state()).toEqual({ phase: "ok", list: [VPN], error: "" });
    expect(probeHint(state())).toBeNull();
  });

  it("Fehler und leere Liste werden gemeldet, danach geht es weiter", async () => {
    const { calls, probe, state } = setup();
    probe.poll();
    calls[0].fail("kaputt");
    await turn();
    expect(probeHint(state())).toEqual({ text: "Die Adapter lassen sich nicht abfragen: kaputt", retry: true });
    probe.poll();
    // Die stille Wiederholung lässt den Hinweis stehen, statt zu flackern
    expect(state().phase).toBe("error");
    calls[1].ok([]);
    await turn();
    expect(probeHint(state())).toEqual({ text: "Windows meldet keinen aktiven Netzwerkadapter.", retry: true });
  });

  it("bekannte Adapter bleiben bei einem späteren Fehler stehen", async () => {
    const { calls, probe, state } = setup();
    probe.poll();
    calls[0].ok([VPN]);
    await turn();
    probe.poll();
    calls[1].fail("x");
    await turn();
    expect(state().list).toEqual([VPN]);
  });
});

describe("savedStatus", () => {
  const s = (phase: ProbeState["phase"], list: NetInterface[] = []): ProbeState => ({ phase, list, error: "" });
  it("„nicht verbunden“ nur nach einer echten Antwort", () => {
    expect(savedStatus("Mullvad", s("searching"))).toBe("checking");
    expect(savedStatus("Mullvad", s("slow"))).toBe("checking");
    expect(savedStatus("Mullvad", s("error"))).toBe("checking");
    expect(savedStatus("Mullvad", s("ok"))).toBe("missing");
    expect(savedStatus("Mullvad", s("ok", [VPN]))).toBe("listed");
  });
});

describe("dropsProtection", () => {
  it("nur der Wechsel von einem Adapter auf alle hebt den Schutz auf", () => {
    expect(dropsProtection("Mullvad", null)).toBe(true);
    expect(dropsProtection("Mullvad", "Ethernet")).toBe(false);
    expect(dropsProtection(null, "Mullvad")).toBe(false);
    expect(dropsProtection(null, null)).toBe(false);
  });
});
