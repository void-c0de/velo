// Vitest lädt sonst die Server-Fassung von Svelte, in der $state und $effect nicht reagieren.
// Hier werden die .svelte.ts-Module wie in der echten Oberfläche für den Browser übersetzt.

import { compileModule } from "svelte/compiler";
import ts from "typescript";

const sources = import.meta.glob<string>("../*.svelte.ts", { query: "?raw", import: "default", eager: true });
const plain = import.meta.glob<object>(["../*.ts", "!../*.test.ts", "!../*.svelte.ts"]);
const SVELTE = "../../../node_modules/svelte/src/";

const compile = (code: string, module: ts.ModuleKind) =>
  ts.transpileModule(code, { compilerOptions: { module, target: ts.ScriptTarget.ESNext, verbatimModuleSyntax: module === ts.ModuleKind.ESNext } }).outputText;

const loaded = new Map<string, Promise<object>>();

function load(name: string): Promise<object> {
  if (!loaded.has(name)) loaded.set(name, resolve(name));
  return loaded.get(name)!;
}

async function resolve(name: string): Promise<object> {
  if (name === "svelte/reactivity") return import(/* @vite-ignore */ `${SVELTE}reactivity/index-client.js`);
  if (name === "svelte/internal/client") return import(/* @vite-ignore */ `${SVELTE}internal/client/index.js`);
  if (name === "@tauri-apps/api/core") return import("@tauri-apps/api/core");
  if (name === "@tauri-apps/api/event") return import("@tauri-apps/api/event");
  if (!name.startsWith("./")) return {};
  const source = sources[`.${name}.ts`];
  if (source === undefined) return plain[`.${name}.ts`]();
  const { js } = compileModule(compile(source, ts.ModuleKind.ESNext), { generate: "client", filename: `${name}.js` });
  const code = compile(js.code, ts.ModuleKind.CommonJS);
  const needs = new Map<string, object>();
  for (const [, dep] of code.matchAll(/require\("([^"]+)"\)/g)) needs.set(dep, await load(dep));
  const exports = {};
  new Function("require", "exports", code)((dep: string) => needs.get(dep), exports);
  return exports;
}

/** `name` wie im Import, zum Beispiel „./downloads.svelte“ */
export const loadClient = <T>(name: string) => load(name) as Promise<T>;

/** Zählt, wie oft die Oberfläche `read` neu auswerten würde. */
export async function watch(read: () => unknown) {
  const $ = (await load("svelte/internal/client")) as {
    effect_root(f: () => void): () => void;
    user_effect(f: () => void): void;
    flush(): void;
  };
  let runs = 0;
  const stop = $.effect_root(() => $.user_effect(() => (void read(), void runs++)));
  $.flush();
  return {
    stop,
    /** Läufe seit dem letzten Aufruf, nachdem `change` gewirkt hat */
    after(change: () => void): number {
      const before = runs;
      change();
      $.flush();
      return runs - before;
    },
  };
}
