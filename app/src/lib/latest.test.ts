import { describe, expect, it } from "vitest";
import { LatestWriter } from "./latest";

/** Schreiber, dessen Aufrufe der Test einzeln abschließt */
function manual() {
  const calls: { value: number; ok: () => void; fail: (e: unknown) => void }[] = [];
  const writer = new LatestWriter<number>(
    (value) => new Promise<void>((ok, fail) => calls.push({ value, ok, fail })),
  );
  return { calls, writer };
}
const turn = () => new Promise((r) => setTimeout(r, 0));

describe("LatestWriter", () => {
  it("schreibt nie gleichzeitig und überspringt überholte Werte", async () => {
    const { calls, writer } = manual();
    const all = [writer.push(1), writer.push(2), writer.push(3)];
    expect(calls.map((c) => c.value)).toEqual([1]);
    calls[0].ok();
    await turn();
    expect(calls.map((c) => c.value)).toEqual([1, 3]);
    calls[1].ok();
    await Promise.all(all);
    expect(calls).toHaveLength(2);
  });
  it("der letzte Wert wird auch nach einem Fehler geschrieben", async () => {
    const { calls, writer } = manual();
    const p = writer.push(1);
    void writer.push(2);
    calls[0].fail("kaputt");
    await turn();
    expect(calls.map((c) => c.value)).toEqual([1, 2]);
    calls[1].ok();
    await p;
  });
  it("scheitert der letzte Wert, erfährt es der Aufrufer, danach geht es weiter", async () => {
    const { calls, writer } = manual();
    const p = writer.push(1);
    calls[0].fail("kaputt");
    await expect(p).rejects.toBe("kaputt");
    const q = writer.push(2);
    calls[1].ok();
    await q;
  });
});
