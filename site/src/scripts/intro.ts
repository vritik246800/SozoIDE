// The intro of the landing page (DESIGN.md §2.5): the flower of SozoIDE drawn stroke by stroke in
// SVG by anime.js, the name decoded from ASCII, then the flower turns into characters that burst
// out while the page shows through. Once a visit (sessionStorage), never with reduced motion; a
// click, a key or the wheel jumps to the burst. `introDone` settles when the page is in view.
import { animate, createTimeline, set, stagger, svg } from 'animejs';
import { anthers, petals, ring, stamens, tomoe } from '../data/flower';
import { GLYPHS, color, motion, root, scramble } from './terminal';

let settle: () => void = () => {};
export const introDone = new Promise<void>((done) => (settle = done));

const intro = document.querySelector<HTMLElement>('[data-intro-cover]');
if (intro && root.dataset.intro === 'on' && motion.matches) play(intro);
else {
  intro?.remove();
  delete root.dataset.intro;
  settle();
}

function play(intro: HTMLElement) {
  root.dataset.intro = 'run';
  try {
    sessionStorage.setItem('sozo-intro', 'seen');
  } catch {
    // Without storage the intro shows on every page load.
  }
  const flower = intro.querySelector<SVGSVGElement>('svg')!;
  const word = intro.querySelector<HTMLElement>('[data-intro-word]')!;
  const canvas = intro.querySelector<HTMLCanvasElement>('canvas')!;
  const strokes = svg.createDrawable(intro.querySelectorAll('.petal, .ring, .tomoe path, .stamen'));
  set(strokes, { draw: '0 0' });
  set(intro.querySelectorAll('.anther'), { scale: 0 });
  word.style.visibility = 'hidden';
  intro.classList.add('drawing');

  const timeline = createTimeline({ defaults: { ease: 'inOutQuad' } })
    .add(svg.createDrawable(intro.querySelectorAll('.petal')), { draw: ['0 0', '0 1'], duration: 760, delay: stagger(90) }, 0)
    .add(svg.createDrawable(intro.querySelectorAll('.ring, .tomoe path')), { draw: ['0 0', '0 1'], duration: 560 }, 380)
    .add(intro.querySelector('.tomoe')!, { rotate: [-200, 0], duration: 1100, ease: 'outCubic' }, 380)
    .add(svg.createDrawable(intro.querySelectorAll('.stamen')), { draw: ['0 0', '0 1'], duration: 280, delay: stagger(60) }, 820)
    .add(intro.querySelectorAll('.anther'), { scale: [0, 1], duration: 320, delay: stagger(60), ease: 'outBack' }, 1000)
    .call(() => {
      word.style.visibility = '';
      scramble(word, 650);
    }, 860)
    .call(() => burst(), 1950);

  let burst = () => {
    burst = () => {};
    timeline.pause();
    for (const event of ['pointerdown', 'keydown', 'wheel', 'touchstart']) removeEventListener(event, skip);
    dissolve(intro, flower, word, canvas);
  };
  const skip = () => burst();
  for (const event of ['pointerdown', 'keydown', 'wheel', 'touchstart']) addEventListener(event, skip, { passive: true });
}

/** The flower as characters where its strokes are, flickering, then flying out as the veil lifts. */
function dissolve(intro: HTMLElement, flower: SVGSVGElement, word: HTMLElement, canvas: HTMLCanvasElement) {
  const context = canvas.getContext('2d')!;
  const ratio = Math.min(devicePixelRatio || 1, 2);
  canvas.width = Math.round(innerWidth * ratio);
  canvas.height = Math.round(innerHeight * ratio);
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  const size = Math.max(10, Math.min(15, innerWidth / 70));
  context.font = `700 ${size}px ui-monospace, "SF Mono", "Cascadia Mono", Menlo, Consolas, monospace`;
  context.textAlign = 'center';
  context.textBaseline = 'middle';
  const cell = { w: context.measureText('M').width, h: size * 1.2 };

  // Which cells the strokes cover, tested on the same paths a little wider than drawn.
  const probe = document.createElement('canvas').getContext('2d')!;
  const shapes: [Path2D, number][] = [
    ...petals.map((d) => [new Path2D(d), 6] as [Path2D, number]),
    ...[ring, ...tomoe, ...stamens, ...anthers].map((d) => [new Path2D(d), 3.5] as [Path2D, number]),
  ];
  const box = flower.getBoundingClientRect();
  const scale = 340 / box.width;
  const [centerX, centerY] = [box.left + box.width / 2, box.top + box.height / 2];
  const colors = [color(6), color(14), color(6), color(12), color(13)];
  const glyph = () => GLYPHS[Math.floor(Math.random() * GLYPHS.length)];
  const cells: { x: number; y: number; vx: number; vy: number; color: string; glyph: string }[] = [];
  for (let y = box.top + cell.h / 2; y < box.bottom; y += cell.h) {
    for (let x = box.left + cell.w / 2; x < box.right; x += cell.w) {
      const [fx, fy] = [(x - centerX) * scale, (y - centerY) * scale];
      const hit = shapes.some(([shape, width]) => {
        probe.lineWidth = width + cell.w * scale * 0.9;
        return probe.isPointInStroke(shape, fx, fy);
      });
      if (!hit) continue;
      const angle = Math.atan2(y - centerY, x - centerX) + (Math.random() - 0.5) * 0.8;
      const speed = 120 + Math.random() * Math.max(innerWidth, innerHeight) * 0.6;
      cells.push({ x, y, vx: Math.cos(angle) * speed, vy: Math.sin(angle) * speed, color: colors[cells.length % colors.length], glyph: glyph() });
    }
  }

  flower.style.visibility = 'hidden';
  const progress = { value: 0 };
  const draw = () => {
    context.clearRect(0, 0, innerWidth, innerHeight);
    // The first third holds the flower in characters; then they fly, slowing, and fade.
    const flight = Math.max(0, (progress.value - 0.35) / 0.65);
    const travel = 1 - (1 - flight) ** 3;
    context.globalAlpha = 1 - flight;
    for (const one of cells) {
      if (Math.random() < 0.18) one.glyph = glyph();
      context.fillStyle = one.color;
      context.fillText(one.glyph, one.x + one.vx * travel, one.y + one.vy * travel);
    }
    context.globalAlpha = 1;
  };
  animate(word, { opacity: [1, 0], translateY: [0, -12], duration: 420, delay: 160, ease: 'outCubic' });
  // The page can be clicked from the first character on.
  intro.style.pointerEvents = 'none';
  animate(intro.querySelector('.intro-veil')!, { opacity: [1, 0], duration: 620, delay: 420, ease: 'outCubic' });
  animate(progress, {
    value: 1,
    duration: 1200,
    ease: 'linear',
    onUpdate: draw,
    onComplete: () => {
      intro.remove();
      delete root.dataset.intro;
      settle();
    },
  });
  // The page under the veil starts its own entrance as the characters leave.
  setTimeout(settle, 480);
}
