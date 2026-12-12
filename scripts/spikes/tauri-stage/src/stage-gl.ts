// 舞台层 WebGL2 变体：全部图元用实例化绘制，4000 个字符粒子的运动与渐隐在顶点着色器里算，
// 每帧 CPU 只上传 ~60 个矩形的几十个 float + 几个 uniform。与 Canvas2D 版同一时间轴、同一令牌。
// 与 Canvas2D 版的唯一差异：铅笔的 ±0.12° 抖动没有做（4 条边各 ≤4 px 偏移，不影响成本对比）。
import {
  CELL_PX, EMIT, FADE, GHOST, GLYPHS, GLYPH_PX, GRID, PEN, PEN_WIDTH_PX, RULER_IN, RULER_OUT,
  RULER_THICKNESS_PX, easeIn, easeOut, progress, type Rect,
} from "./stage-timeline";
import { makeAtlas, type Particle } from "./stage-draw";
import { stageTokens as tk } from "./tokens-stage";

type Rgba = [number, number, number, number];
const parse = (s: string): Rgba => {
  const m = s.match(/rgba\((\d+),(\d+),(\d+),([\d.]+)\)/)!;
  return [+m[1] / 255, +m[2] / 255, +m[3] / 255, +m[4]];
};
const COLORS = { grid: parse(tk.grid), ruler: parse(tk.ruler), ink: parse(tk.ink), ghost: parse(tk.ghost) };
const MAX_RECTS = 256;

const QUAD = `vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));`;
const RECT_VS = `#version 300 es
in vec4 a_rect; in vec4 a_color; uniform vec2 u_res; out vec4 v_color;
void main() { ${QUAD}
  vec2 p = a_rect.xy + corner * a_rect.zw;
  gl_Position = vec4(p.x / u_res.x * 2.0 - 1.0, 1.0 - p.y / u_res.y * 2.0, 0.0, 1.0);
  v_color = a_color; }`;
const RECT_FS = `#version 300 es
precision mediump float; in vec4 v_color; uniform float u_alpha; out vec4 o;
void main() { o = v_color * u_alpha; }`;
const PART_VS = `#version 300 es
in vec4 a_p0; in vec3 a_p1; uniform vec2 u_res; uniform float u_t; uniform float u_count;
out vec2 v_uv; out float v_alpha;
void main() { ${QUAD}
  float age = u_t - a_p1.x;
  float life = ${EMIT.life.toFixed(2)};
  v_alpha = min(1.0, age / 0.3) * min(1.0, (life - age) / 0.6);
  if (age < 0.0 || age > life) { gl_Position = vec4(2.0, 2.0, 0.0, 1.0); return; }
  float g = mod(floor(age / a_p1.z + a_p1.y), u_count);
  vec2 p = a_p0.xy + a_p0.zw * age + corner * ${GLYPH_PX.toFixed(1)};
  gl_Position = vec4(p.x / u_res.x * 2.0 - 1.0, 1.0 - p.y / u_res.y * 2.0, 0.0, 1.0);
  v_uv = vec2((g + corner.x) / u_count, corner.y); }`;
const PART_FS = `#version 300 es
precision mediump float; in vec2 v_uv; in float v_alpha; uniform sampler2D u_atlas; uniform float u_alpha; out vec4 o;
void main() { o = texture(u_atlas, v_uv) * (v_alpha * u_alpha); }`;

function program(gl: WebGL2RenderingContext, vs: string, fs: string): WebGLProgram {
  const p = gl.createProgram()!;
  for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]] as const) {
    const sh = gl.createShader(type)!;
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(sh) ?? "shader");
    gl.attachShader(p, sh);
  }
  gl.linkProgram(p);
  return p;
}

/** 把一个实例属性绑到 buffer 的某一段（按 float 偏移），divisor=1 表示每实例推进一次。 */
function instanceAttr(gl: WebGL2RenderingContext, prog: WebGLProgram, name: string, size: number, stride: number, offset: number) {
  const loc = gl.getAttribLocation(prog, name);
  gl.enableVertexAttribArray(loc);
  gl.vertexAttribPointer(loc, size, gl.FLOAT, false, stride * 4, offset * 4);
  gl.vertexAttribDivisor(loc, 1);
}

/** 目标时刻 t 的所有矩形：x,y,w,h + 预乘 rgba（8 个 float）。 */
function buildRects(w: number, h: number, r: Rect, t: number): Float32Array {
  const out = new Float32Array(MAX_RECTS * 8);
  let n = 0;
  const push = (x: number, y: number, ww: number, hh: number, c: Rgba, a = 1) => {
    if (ww <= 0 || hh <= 0 || n >= MAX_RECTS) return;
    const al = c[3] * a;
    out.set([x, y, ww, hh, c[0] * al, c[1] * al, c[2] * al, al], n++ * 8);
  };
  const cols = Math.ceil(w / CELL_PX) + 1, rows = Math.ceil(h / CELL_PX) + 1;
  for (let i = 0; i < cols; i++) push(i * CELL_PX, 0, 1, h * easeOut(progress(t, i * GRID.spread / (cols - 1), GRID.line)), COLORS.grid);
  for (let i = 0; i < rows; i++) push(0, i * CELL_PX, w * easeOut(progress(t, i * GRID.spread / (rows - 1), GRID.line)), 1, COLORS.grid);
  const rulerY = -40 + (r.y - RULER_THICKNESS_PX + 40) * easeOut(progress(t, RULER_IN.start, RULER_IN.dur))
    - (r.y + 40) * easeIn(progress(t, RULER_OUT.start, RULER_OUT.dur));
  push(0, rulerY, w, RULER_THICKNESS_PX, COLORS.ruler);
  const p = (i: number) => progress(t, PEN.start + i * PEN.edge, PEN.edge);
  const hw = PEN_WIDTH_PX;
  push(r.x, r.y - hw / 2, r.w * p(0), hw, COLORS.ink);
  push(r.x + r.w - hw / 2, r.y, hw, r.h * p(1), COLORS.ink);
  push(r.x + r.w - r.w * p(2), r.y + r.h - hw / 2, r.w * p(2), hw, COLORS.ink);
  push(r.x - hw / 2, r.y + r.h - r.h * p(3), hw, r.h * p(3), COLORS.ink);
  const gp = progress(t, GHOST.start, GHOST.dur);
  push(r.x, r.y - 30 * (1 - easeOut(gp)), r.w, r.h, COLORS.ghost, gp);
  return out.subarray(0, n * 8);
}

export interface GlRenderer {
  setup(w: number, h: number, particles: Particle[]): void;
  frame(t: number, rect: Rect): void;
  clear(): void;
}

export function createGlRenderer(canvas: HTMLCanvasElement): GlRenderer {
  const gl = canvas.getContext("webgl2", { alpha: true, premultipliedAlpha: true, antialias: false })!;
  const rectProg = program(gl, RECT_VS, RECT_FS);
  const partProg = program(gl, PART_VS, PART_FS);
  const rectVao = gl.createVertexArray()!, partVao = gl.createVertexArray()!;
  const rectBuf = gl.createBuffer()!, partBuf = gl.createBuffer()!;
  gl.bindVertexArray(rectVao);
  gl.bindBuffer(gl.ARRAY_BUFFER, rectBuf);
  gl.bufferData(gl.ARRAY_BUFFER, MAX_RECTS * 32, gl.DYNAMIC_DRAW);
  instanceAttr(gl, rectProg, "a_rect", 4, 8, 0);
  instanceAttr(gl, rectProg, "a_color", 4, 8, 4);
  const tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, makeAtlas());
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  let size = [1, 1];
  let count = 0;
  return {
    setup(w, h, ps) {
      size = [w, h];
      gl.viewport(0, 0, w, h);
      count = ps.length;
      const data = new Float32Array(count * 7);
      ps.forEach((q, i) => data.set([q.x, q.y, q.vx, q.vy, q.born, q.phase, q.period], i * 7));
      gl.bindVertexArray(partVao);
      gl.bindBuffer(gl.ARRAY_BUFFER, partBuf);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      instanceAttr(gl, partProg, "a_p0", 4, 7, 0);
      instanceAttr(gl, partProg, "a_p1", 3, 7, 4);
    },
    frame(t, rect) {
      const alpha = 1 - progress(t, FADE.start, FADE.dur);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      const rects = buildRects(size[0], size[1], rect, t);
      gl.useProgram(rectProg);
      gl.uniform2f(gl.getUniformLocation(rectProg, "u_res"), size[0], size[1]);
      gl.uniform1f(gl.getUniformLocation(rectProg, "u_alpha"), alpha);
      gl.bindVertexArray(rectVao);
      gl.bindBuffer(gl.ARRAY_BUFFER, rectBuf);
      gl.bufferSubData(gl.ARRAY_BUFFER, 0, rects);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, rects.length / 8);
      if (!count) return;
      gl.useProgram(partProg);
      gl.uniform2f(gl.getUniformLocation(partProg, "u_res"), size[0], size[1]);
      gl.uniform1f(gl.getUniformLocation(partProg, "u_t"), t);
      gl.uniform1f(gl.getUniformLocation(partProg, "u_alpha"), alpha);
      gl.uniform1f(gl.getUniformLocation(partProg, "u_count"), GLYPHS.length);
      gl.bindVertexArray(partVao);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, count);
    },
    clear() {
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
    },
  };
}
