interface WaveExports {
  memory: WebAssembly.Memory;
  prepare(length: number): number;
  run(): number;
  output(): number;
}

let engine: WaveExports | undefined;
export const waveReady = () => engine !== undefined;
export async function loadWave(bytes?: BufferSource) {
  const binary: BufferSource = bytes !== undefined ? bytes : await fetch("/wave.wasm", { cache: "no-cache" }).then(r => {
    if (!r.ok) throw new Error("波形模块加载失败");
    return r.arrayBuffer();
  });
  const { instance } = await WebAssembly.instantiate(binary);
  engine = instance.exports as unknown as WaveExports;
}

export function calculate<T>(request: object): T {
  if (!engine) throw new Error("波形模块不可用，请检查 wave.wasm 后刷新");
  const input = new TextEncoder().encode(JSON.stringify(request));
  const ptr = engine.prepare(input.length);
  new Uint8Array(engine.memory.buffer, ptr, input.length).set(input);
  const length = engine.run();
  const output = new Uint8Array(engine.memory.buffer, engine.output(), length);
  const result = JSON.parse(new TextDecoder().decode(output));
  if (result?.error) throw new Error(result.error);
  return result;
}
