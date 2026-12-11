// 舞台层入口：等 Rust 发 "stage-play"（预热）或读 window.__PLAY__（按需创建），播放 6 s 动画后停掉渲染循环。
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { drawFrame, makeAtlas, makeParticles } from "./stage-draw";
import { createGlRenderer, type GlRenderer } from "./stage-gl";
import { ANIM_END_S, type PlayPayload } from "./stage-timeline";

const canvas = document.getElementById("stage") as HTMLCanvasElement;
// 渲染器由 Rust 的 --renderer 参数经初始化脚本注入；一个 canvas 只能取一种上下文，所以启动时就定下来
const kind = (window as unknown as { __RENDERER__?: string }).__RENDERER__ ?? "canvas";
const ctx = kind === "canvas" ? canvas.getContext("2d")! : null;
const atlas = ctx ? makeAtlas() : null;
const gl: GlRenderer | null = kind === "gl" ? createGlRenderer(canvas) : null; // 页面加载时就编译着色器（预热）
let playing = false;

const wallNow = () => performance.timeOrigin + performance.now();

function play(p: PlayPayload) {
  if (playing) return;
  playing = true;
  // 画布按物理像素分辨率：与目标矩形（物理像素）同一坐标系，不受 devicePixelRatio 影响
  canvas.width = Math.round(window.innerWidth * window.devicePixelRatio);
  canvas.height = Math.round(window.innerHeight * window.devicePixelRatio);
  const particles = makeParticles(p.particles, canvas.width, canvas.height);
  gl?.setup(canvas.width, canvas.height, particles);
  const intervals: number[] = [];
  let first = 0;
  let last = 0;
  const step = (ts: number) => {
    if (!first) {
      first = ts;
      // 第一次 rAF 回调 = M3 口径；再多等一帧，拿到“首帧内容已提交”的上界
      const raf1 = wallNow();
      requestAnimationFrame(() => {
        void invoke("stage_first_frame", { t0: p.t0, raf1, raf2: wallNow(), visibility: document.visibilityState });
      });
    } else {
      intervals.push(ts - last);
    }
    last = ts;
    const t = (ts - first) / 1000;
    if (t >= ANIM_END_S) return finish(intervals, p.particles);
    if (gl) gl.frame(t, p.rect);
    else drawFrame(ctx!, canvas.width, canvas.height, p.rect, t, atlas!, particles);
    requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

function finish(intervals: number[], particles: number) {
  if (gl) gl.clear();
  else ctx!.clearRect(0, 0, canvas.width, canvas.height); // 隐藏前清空，下次显示不会闪上次的残影
  playing = false;
  void invoke("stage_frames", { intervals, particles });
  void invoke("stage_done");
}

void listen<PlayPayload>("stage-play", (e) => play(e.payload));
const preset = (window as unknown as { __PLAY__: PlayPayload | null }).__PLAY__;
if (preset) play(preset);
else void invoke("stage_ready");
