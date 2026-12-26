export type Size = { width: number; height: number };
export type Area = Size & { scale: number };
export type Frame = Size & { x: number; y: number };
export type Suggestion = { kind: "keep" | "move" | "resize"; frame: Frame };
export type DisplayRange = { required: Size; from: Size; to: Size };
export type Evaluate = (area: Area, current: Frame, layout?: DisplayRange) => Suggestion | null;

export async function loadComfort(base64: string): Promise<Evaluate> {
  const bytes = Uint8Array.from(atob(base64), c => c.charCodeAt(0));
  const { instance } = await WebAssembly.instantiate(bytes);
  const { memory, recommend } = instance.exports;
  if (!(memory instanceof WebAssembly.Memory) || typeof recommend !== "function") {
    throw Error("无法加载窗口建议");
  }
  return (area, current, layout) => {
    const dpi = Math.round(area.scale * 96 / 100);
    const values = layout ? [layout.required, layout.from, layout.to].flatMap(s => [s?.width, s?.height])
      : [0, 0, 0, 0, 0, 0];
    if (layout && values.some(n => !Number.isInteger(n) || n < 1 || n > 0x7fffffff)) return null;
    const address = recommend(area.width, area.height, dpi, current.x, current.y, current.width, current.height,
      layout ? 1 : 0, ...values);
    if (!address) return null;
    // 与 scripts/preview-comfort.rs 的 OUTPUT 对应。每次调用后立即取值，不跨调用共享视图。
    const [code, x, y, width, height] = new Int32Array(memory.buffer, address, 5);
    const kind = ([null, "keep", "move", "resize"] as const)[code];
    return kind ? { kind, frame: { x, y, width, height } } : null;
  };
}
