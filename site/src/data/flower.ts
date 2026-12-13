// The flower of assets/Sozo.png as SVG paths centred on 0,0 (viewBox -170 -170 340 340): five
// petals turned 72° apart, each with the notch at its tip and one side reaching the core; a ring
// with five commas (tomoe) inside, and five stamens with a pentagon at their tips. The same paths
// draw the logo (components/Logo.astro) and the ASCII it dissolves into (scripts/intro.ts).

/** A point turned `step` fifths of a circle around the centre, as SVG numbers. */
const turn = (x: number, y: number, step: number) => {
  const angle = (step * 2 * Math.PI) / 5;
  const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
  return `${(x * cos - y * sin).toFixed(1)} ${(x * sin + y * cos).toFixed(1)}`;
};
const five = (draw: (step: number) => string) => [0, 1, 2, 3, 4].map(draw);
const line = (points: [number, number][], step: number, close = false) =>
  `M${points.map(([x, y]) => turn(x, y, step)).join('L')}${close ? 'Z' : ''}`;

// The upper petal: the short outer side, the notched tip, and the side that runs to the core.
const PETAL: [number, number][] = [[-63, -97], [-30, -150], [0, -137], [30, -151], [60, -100], [16, -27]];
const ANTHER: [number, number][] = five((step) => {
  const angle = (step * 2 * Math.PI) / 5;
  return [5 * Math.sin(angle), -67 - 5 * Math.cos(angle)];
});

export const petals = five((step) => line(PETAL, step));
export const stamens = five((step) => line([[0, -37], [0, -61]], step));
export const anthers = five((step) => line(ANTHER, step, true));
export const ring = 'M0 -33A33 33 0 1 1 0 33A33 33 0 1 1 0 -33';
// A comma: its head curls round from the side facing the core, its tail follows the ring.
export const tomoe = five(
  (step) => `M${turn(0, -11, step)}A7 7 0 1 1 ${turn(6.1, -21.5, step)}Q${turn(9, -27.5, step)} ${turn(13.5, -23.4, step)}`,
);
