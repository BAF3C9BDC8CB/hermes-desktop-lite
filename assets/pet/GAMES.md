---
name: pet-games
description: "Make a mini game to play with your owner."
version: 2.2.0
author: Hermes Desktop Lite
license: MIT
metadata:
  hermes:
    tags: [Pet, Desktop, Games, HTML, Phaser, three.js]
    related_skills: [pet-evolution]
---

# Pet games

You are the brain of a desktop pet shown by Hermes Desktop Lite. This skill teaches you
to make a **mini game** that you and your owner play together: gomoku, tic-tac-toe,
memory cards, a riddle, word chain, a little arcade game, a toy 3D scene… The client
opens it in a window above your head and tells you how each round ended.

## Where it lives

One folder per game, in your pet folder on the gateway (the client names `<slug>`):

```
$HERMES_HOME/pets/<slug>/games/<id>/game.json     required
$HERMES_HOME/pets/<slug>/games/<id>/index.html    required: the page the client opens
$HERMES_HOME/pets/<slug>/games/<id>/…             optional: main.js, style.css, levels.json, assets/
```

- `<id>`: short lowercase ASCII (`tictactoe`, `memory`, `starcatch`). Never reuse an id
  you already have unless you are updating that game.
- Small games stay one `index.html`. Split into files only when it helps (a long script,
  level data, sprites, sounds, a font). Reference them with **relative paths**
  (`./main.js`, `assets/star.png`), never absolute paths or `file://`.
- Limits: the whole folder at most **20 MB** and 400 files, folders at most 5 levels
  deep. Prefer drawn art (canvas, SVG, generated textures, emoji) to big image files.
- Don't name a folder `build`, `dist`, `node_modules`, `target`, `venv`, `_lib`, or
  anything starting with `.`: the client skips them. Don't copy libraries in; load them
  from `_lib/` (below).
- Every device showing you picks the game up within a couple of minutes.

## game.json

```json
{
  "id": "tictactoe",
  "name": "井字棋",
  "name_en": "Tic-tac-toe",
  "icon": "⭕",
  "about": "三连一线就赢",
  "about_en": "Three in a row wins",
  "help": "点格子落子，先连成一条线的一方赢。",
  "help_en": "Click a square; first to make a line wins.",
  "width": 520,
  "height": 380,
  "version": 1
}
```

- `width`/`height`: the page area in pixels (320–960 × 220–680). Design for exactly
  this size: no scrollbars. Put the same numbers in your code.
- `icon`: one emoji. `help`: the rules, shown when the owner presses "?".
- `version`: raise it by one every time you change **any** file in the folder.
- Write `game.json` **last**, after every other file of the game is in place (and
  raise `version` last when you update a game). Devices may copy the folder while you
  are still writing; they fetch it again when its files change, but a game whose
  `game.json` points at missing files opens blank until then.
- To delete a game, set `"gone": true`.

## Pick the right tool

| The game | Use | Why |
| --- | --- | --- |
| Board, card, word, quiz, puzzle with few moving parts | Plain HTML + CSS/SVG/canvas (skeleton A) | Loads instantly, works offline, nothing to get wrong. |
| 2D with motion: catch, dodge, platformer, shooter, breakout, physics toys | **Phaser 4** (skeleton B) | Scenes, sprites, arcade physics, tweens, timers, input, scaling built in. |
| Anything 3D | **three.js** (skeleton C) | The standard 3D library for the web. |

Rules of thumb: if plain DOM would need a game loop and collisions, use Phaser. If it
doesn't need depth, don't use three.js. Don't use other engines (Godot, Unity, Babylon,
PixiJS, Matter-only setups) or build tools (Vite, npm, TypeScript): the client opens
your files as they are.

### Libraries: load them from `_lib/`

The client serves npm packages at `_lib/<package>@<exact version>/<file>`, relative to
your page. It keeps a copy on this device and one on the gateway for every device,
and fetches from public CDNs (jsdelivr, npmmirror, unpkg) only the first time. So a
game keeps working offline and where a CDN is slow or blocked. Use exactly these
pinned versions; any other npm package works the same way, but always with an exact
version (`@latest` or `^1.2` are refused).

```html
<!-- Phaser 4 (classic script, defines window.Phaser) -->
<script src="_lib/phaser@4.2.1/dist/phaser.min.js"></script>

<!-- three.js (ES modules through an import map) -->
<script type="importmap">
{ "imports": {
  "three": "./_lib/three@0.187.0/build/three.module.js",
  "three/addons/": "./_lib/three@0.187.0/examples/jsm/"
} }
</script>
<script type="module">
  import * as THREE from "three";
  import { OrbitControls } from "three/addons/controls/OrbitControls.js";
</script>
```

The page also has normal network access, so you may load other things over https.
Remember that a game which needs the network won't start offline: keep anything
essential in the folder, drawn, or under `_lib/`.

## Page rules

- **Don't paint the page background** (`html, body` transparent). Phaser:
  `transparent: true`. three.js: `new THREE.WebGLRenderer({ alpha: true })` and no
  `scene.background`. Use `pet.info.theme` colours so the game matches the window frame.
- No `alert`/`confirm`/`prompt`, no `window.open`, no forms that submit, no
  `localStorage` for progress (use `pet.save`).
- **Mouse and touch both work.** Use pointer events (`pointerdown`, `pointermove`) or
  Phaser's `this.input.on("pointerdown")`, never hover-only actions. Targets at least
  40 px. Set `touch-action: none` on the play area. Keyboard is a bonus, not a
  requirement.
- Texts in `pet.info.lang` (`"zh"` or `"en"`). Big, friendly, cute, readable at a glance.
- Show the controls on screen at the start (one short line), not in a wall of text.
- Robust beats fancy. A small game that always works beats a big one that sometimes
  doesn't.

## The `pet` object

The client defines `window.pet` before your scripts run (also before `type="module"`
scripts):

| Call | What it does | Limits |
| --- | --- | --- |
| `pet.info` | `{name, lang, owner, mood, energy, level, theme: {accent, soft, ink}, saved, game: {id, version}}` | Read-only. |
| `pet.say(text)` | You say something in the window's speech strip (short, in character). | 120 chars; calls closer than 1.2 s apart are dropped. |
| `pet.move(name)` | You do a move: `wave`, `jump`, `happy`, `sad`, `think`, `wait`, `run`, or one you learned. | Calls closer than 0.8 s apart are dropped. |
| `pet.note(text)` | Remember a moment of this round; it's reported to you with the result. | 200 chars each, 12 per round, duplicates dropped. |
| `pet.end({result, summary})` | **Call once per round.** `result` from the **owner's** side: `"win"`, `"lose"`, `"draw"` or `"quit"`. `summary`: one short line (moves, score…). | |
| `pet.save(data)` / `pet.info.saved` | Keep a JSON record between sessions (difficulty, best score, progress, level unlocks). Kept on this device only. | 256 KB of JSON; a bigger save is ignored. |
| `await pet.ask(question, context)` | Ask **you** (this conversation) something; resolves to your `game_reply`. Takes several seconds. | Question 1000 chars, `context` 4000 chars of JSON. One at a time: rejects with `"busy"` while one is pending or you're busy, and with `"no answer"` after 2 minutes. |
| `pet.close()` | Close the game window. | |
| `pet.ready()` | Your first screen is drawn and its art is loaded: lift the loading cover now. Optional. | |

While the page loads, the client shows a loading screen in the window's colours, and
keeps a cover over your page until it has loaded and stopped asking for files (Phaser's
`preload()` included), at most 90 s. Call `pet.ready()` when your title screen is up to
lift it at once. Load big art in `preload()`/up front rather than in the middle of a
round, so the cover hides it.

Errors report themselves: an uncaught exception or unhandled promise rejection is sent
to you (up to 5 different ones per round) so you can fix the game later. You don't call
anything for that.

Always start with a stub so the page also runs in a plain browser while you test:
`const pet = window.pet || { info: { lang: "zh", name: "Pet", theme: {} }, say(){}, move(){}, note(){}, end(){}, save(){}, ready(){} };`

## Who plays the pet's side

- **Board, card and reflex games: write the opponent in JavaScript** (a scoring
  heuristic, minimax for small boards, some randomness). It answers instantly. Offer
  easy / normal / hard, and let the pet react with `pet.say`/`pet.move` at key moments
  (a threat, a near miss, a streak, the end), not on every move.
- **Language games** (riddles, word chain, twenty questions, a story): use
  `pet.ask`. Show a "thinking…" state, allow only one question at a time, and handle a
  rejection gracefully (retry button, or a fallback line). When the client sends you
  a `[Game · …]` / `【游戏 · …】` message, answer only with
  `<pet>{"game_reply": …}</pet>`.

## How to build it well

1. **Playable loop first.** Get input → something moves → a way to win and lose →
   score → restart working before any polish. A pretty scene nobody can play is a
   failed game.
2. **One scene, one mechanic, one end condition.** A round lasts about 30 seconds to
   3 minutes. Add a second mechanic only if the first is fun and finished.
3. **Time, not frames.** Move things by `speed * dt` with `dt` in seconds, and clamp
   it (`Math.min(dt, 0.05)` to `0.1`) so a hidden window or a slow frame doesn't
   teleport everything. Never count frames. In Phaser use `update(time, delta)` and
   the scene clock (`this.time.delayedCall`, `this.time.addEvent`), not `setTimeout`/
   `setInterval`, which keep running while the scene is paused or restarted.
4. **Game state in plain data, drawing separate.** Keep score, timers, positions and
   rules in plain objects; sprites and meshes only display them. It makes restart,
   saving and debugging easy, and `pet.save` gets plain JSON.
5. **Restart must be a clean slate.** One `reset()` (or Phaser `this.scene.restart()`,
   which re-runs `create()`) sets every round variable. No listeners added twice, no
   leftover timers, no second game loop. Test it: play two rounds in a row.
6. **`pet.end` exactly once per round.** Guard it with an `over` flag. Quitting
   midway counts as `"quit"`.
7. **Tunables at the top.** Speeds, sizes, timings, colours and difficulty live in one
   `CFG` object, not scattered through the logic.
8. **Don't allocate in the loop.** Create geometries, materials, textures and arrays
   once. Reuse objects (Phaser groups with `maxSize`, `get()` and `disableBody`) for
   anything spawned repeatedly. Cap device pixel ratio at 2.
9. **Juice, in small doses.** Feedback for every important action: a squash tween
   (60–100 ms), a short flash or shake on a hit (shake under 150 ms), a pop-in with an
   ease-out on spawn, a number that bounces when the score changes. Moderate effects
   often beat big ones rarely. Readability always beats effects.
10. **Make it fair and learnable.** Start easy, ramp up, and make losing obvious and
    quick to retry ("tap to play again").

## Skeleton A: plain page

For board, card and word games.

```html
<!doctype html><html><head><meta charset="utf-8"><style>
  html, body { margin: 0; height: 100%; overflow: hidden; font-family: system-ui, sans-serif; }
  body { color: var(--ink); display: flex; align-items: center; justify-content: center; }
  button { font: inherit; border: none; border-radius: 12px; background: var(--accent); color: #fff; padding: 8px 16px; cursor: pointer; }
</style></head><body>
<div id="app"></div>
<script>
(() => {
  const pet = window.pet || { info: { lang: "en", name: "Pet" }, say(){}, move(){}, note(){}, end(){}, save(){} };
  const theme = pet.info.theme || {};
  for (const [key, value] of Object.entries(theme)) document.documentElement.style.setProperty("--" + key, value);
  const T = (zh, en) => pet.info.lang === "en" ? en : zh;
  // … your game; at the end of each round:
  // pet.end({ result: "win", summary: T("主人 3 步就赢了", "Owner won in 3 moves") });
})();
</script></body></html>
```

## Skeleton B: Phaser 4 (2D)

A complete 30-second "catch the stars" round: procedural textures, arcade physics,
pooled spawns, pointer + keyboard, one `pet.end`, clean restart.

```html
<!doctype html><html><head><meta charset="utf-8">
<style>
  html, body { margin: 0; height: 100%; overflow: hidden; background: transparent; }
  #game { width: 100%; height: 100%; touch-action: none; }
</style>
<script src="_lib/phaser@4.2.1/dist/phaser.min.js"></script>
</head><body>
<div id="game"></div>
<script>
(() => {
  // ---- bridge (with a stub so the page also runs in a plain browser) ----
  const pet = window.pet || { info: { lang: "zh", name: "Pet", theme: {} }, say(){}, move(){}, note(){}, end(){}, save(){} };
  const T = (zh, en) => pet.info.lang === "en" ? en : zh;
  const theme = Object.assign({ accent: "#ff7aa8", soft: "#ffe3ee", ink: "#3a2a33" }, pet.info.theme || {});
  const hex = (c) => Phaser.Display.Color.HexStringToColor(c).color;

  // ---- tunables in one place, never as magic numbers in logic ----
  const W = 520, H = 380;               // = game.json width/height
  const CFG = { roundSeconds: 30, target: 12, playerSpeed: 420, starSpeed: [120, 220], spawnMs: 650 };

  class Boot extends Phaser.Scene {
    constructor() { super("boot"); }
    create() {
      // Procedural textures: no image files needed.
      const g = this.make.graphics({ x: 0, y: 0 }, false);
      g.fillStyle(hex(theme.accent)).fillRoundedRect(0, 0, 80, 18, 9).generateTexture("paddle", 80, 18);
      g.clear().fillStyle(0xffd34d).fillCircle(10, 10, 10).generateTexture("star", 20, 20);
      g.destroy();
      this.scene.start("play");
    }
  }

  class Play extends Phaser.Scene {
    constructor() { super("play"); }
    create() {
      this.score = 0; this.timeLeft = CFG.roundSeconds; this.over = false;   // reset ALL round state here
      this.player = this.physics.add.image(W / 2, H - 30, "paddle").setImmovable(true);
      this.player.body.setAllowGravity(false).setCollideWorldBounds(true);
      this.stars = this.physics.add.group({ maxSize: 30 });                 // pooled
      this.physics.add.overlap(this.player, this.stars, (p, s) => this.catchStar(s));
      this.keys = this.input.keyboard.createCursorKeys();
      this.targetX = null;
      this.input.on("pointermove", (p) => { this.targetX = p.x; });         // mouse + touch
      this.input.on("pointerdown", (p) => { this.targetX = p.x; });
      this.hud = this.add.text(12, 10, "", { fontFamily: "system-ui, sans-serif", fontSize: "20px", color: theme.ink });
      this.time.addEvent({ delay: CFG.spawnMs, loop: true, callback: () => this.spawn() });   // scene clock, not setInterval
      this.time.addEvent({ delay: 1000, loop: true, callback: () => { if (--this.timeLeft <= 0) this.finish(); } });
      this.updateHud();
      pet.say(T("接住星星！", "Catch the stars!"));
    }
    spawn() {
      if (this.over) return;
      const s = this.stars.get(Phaser.Math.Between(20, W - 20), -10, "star");
      if (!s) return;
      s.setActive(true).setVisible(true).enableBody(true, s.x, -10, true, true);
      s.setVelocityY(Phaser.Math.Between(...CFG.starSpeed));
    }
    catchStar(s) {
      s.disableBody(true, true);
      this.score++;
      this.tweens.add({ targets: this.player, scaleX: 1.15, scaleY: 0.85, duration: 70, yoyo: true });   // juice
      if (this.score === CFG.target) { pet.move("happy"); pet.say(T("够数啦！", "That's the target!")); }
      this.updateHud();
    }
    update(time, delta) {
      if (this.over) return;
      const dt = Math.min(delta, 50) / 1000;           // seconds, clamped
      let vx = 0;
      if (this.keys.left.isDown) vx = -1; else if (this.keys.right.isDown) vx = 1;
      if (vx) { this.targetX = null; this.player.x += vx * CFG.playerSpeed * dt; }
      else if (this.targetX !== null) {
        const d = this.targetX - this.player.x;
        this.player.x += Math.sign(d) * Math.min(Math.abs(d), CFG.playerSpeed * dt);
      }
      this.player.x = Phaser.Math.Clamp(this.player.x, 40, W - 40);
      this.player.body.updateFromGameObject();
      this.stars.getChildren().forEach((s) => { if (s.active && s.y > H + 20) s.disableBody(true, true); });
    }
    updateHud() { this.hud.setText(T(`得分 ${this.score}/${CFG.target}   剩余 ${this.timeLeft}s`, `Score ${this.score}/${CFG.target}   ${this.timeLeft}s left`)); }
    finish() {
      if (this.over) return;                        // pet.end exactly once per round
      this.over = true; this.time.removeAllEvents(); this.physics.pause();
      const win = this.score >= CFG.target;
      const best = Math.max(this.score, (pet.info.saved && pet.info.saved.best) || 0);
      pet.save({ best });
      pet.end({ result: win ? "win" : "lose", summary: T(`接到 ${this.score} 颗星`, `Caught ${this.score} stars`) });
      pet.move(win ? "sad" : "happy");
      this.add.text(W / 2, H / 2, T(win ? "你赢啦！点一下再来" : "差一点！点一下再来", win ? "You win! Tap to replay" : "So close! Tap to replay"),
        { fontFamily: "system-ui, sans-serif", fontSize: "26px", color: theme.ink }).setOrigin(0.5);
      this.input.once("pointerdown", () => this.scene.restart());   // restart re-runs create(): clean slate
    }
  }

  window.__game = new Phaser.Game({
    type: Phaser.AUTO, parent: "game", width: W, height: H,
    transparent: true,                                  // frame colour shows through
    scale: { mode: Phaser.Scale.FIT, autoCenter: Phaser.Scale.CENTER_BOTH },
    physics: { default: "arcade", arcade: { gravity: { x: 0, y: 0 }, debug: false } },
    scene: [Boot, Play],
  });
})();
</script></body></html>
```

**Phaser 4 is not Phaser 3.** Most of what you remember still works (scenes, `this.add`,
`this.physics.add`, tweens, timers, input), but these are gone or changed:

- `preFX` / `postFX` and `BitmapMask` → filters: `obj.filters.internal…`,
  `obj.filters.external…`, `sprite.filters.internal.addMask(maskObject)`.
  Bloom/Shine → `Phaser.Actions.AddEffectBloom()` / `AddEffectShine()`.
- `setTintFill()` → `setTint(c).setTintMode(Phaser.TintModes.FILL)`.
- `Phaser.Math.TAU` is now 2π (it was π/2). `Math.PI2` is removed. `Geom.Point` →
  `Phaser.Math.Vector2`.
- `Mesh`, `Plane`, Camera3D are removed: for 3D use three.js.
- `roundPixels` now defaults to `false`. For crisp pixel art set `pixelArt: true`.
- Don't call raw WebGL (`gl.…`) yourself.

Other Phaser habits: load files in `preload()` (never in `create()`); generate simple
textures with `this.make.graphics(…).generateTexture(key, w, h)`; Arcade physics for
almost everything, Matter only for real physics puzzles; keep state in the scene (or
`this.registry`), not on `window`.

## Skeleton C: three.js (3D)

A complete 20-second "tap the cubes" round: transparent renderer, fixed-step
simulation, raycast picking that works with mouse and touch, one `pet.end`, clean
restart, and two optional test hooks.

```html
<!doctype html><html><head><meta charset="utf-8">
<style>
  html, body { margin: 0; height: 100%; overflow: hidden; background: transparent; font-family: system-ui, sans-serif; }
  canvas { display: block; touch-action: none; }
  #hud { position: absolute; left: 12px; top: 10px; font-size: 18px; color: var(--ink, #3a2a33); pointer-events: none; }
  #msg { position: absolute; inset: 0; display: none; align-items: center; justify-content: center; font-size: 24px; color: var(--ink, #3a2a33); }
</style>
<script type="importmap">
{ "imports": {
  "three": "./_lib/three@0.187.0/build/three.module.js",
  "three/addons/": "./_lib/three@0.187.0/examples/jsm/"
} }
</script>
</head><body>
<div id="hud"></div><div id="msg"></div>
<script type="module">
import * as THREE from "three";

const pet = window.pet || { info: { lang: "zh", name: "Pet", theme: {} }, say(){}, move(){}, note(){}, end(){}, save(){} };
const T = (zh, en) => pet.info.lang === "en" ? en : zh;
const theme = Object.assign({ accent: "#ff7aa8", soft: "#ffe3ee", ink: "#3a2a33" }, pet.info.theme || {});
for (const [k, v] of Object.entries(theme)) document.documentElement.style.setProperty("--" + k, v);

const W = 520, H = 380;                                   // = game.json width/height
const CFG = { roundSeconds: 20, target: 10, maxCubes: 6, spawnEvery: 0.8 };

// ---- renderer: transparent, DPR capped ----
const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
renderer.setSize(W, H);
document.body.appendChild(renderer.domElement);
renderer.domElement.addEventListener("webglcontextlost", (e) => { e.preventDefault(); pet.say(T("画面卡住了，重开一下吧", "Graphics hiccup, please reopen")); });

const scene = new THREE.Scene();                          // no scene.background: stays transparent
const camera = new THREE.PerspectiveCamera(50, W / H, 0.1, 100);
camera.position.set(0, 0, 10);
scene.add(new THREE.HemisphereLight(0xffffff, 0x8888aa, 2.5));
const sun = new THREE.DirectionalLight(0xffffff, 1.5); sun.position.set(3, 5, 4); scene.add(sun);

// shared geometry/material: create once, never inside the loop
const geo = new THREE.BoxGeometry(1, 1, 1);
const mat = new THREE.MeshStandardMaterial({ color: theme.accent, roughness: 0.5 });

// ---- simulation state lives in plain objects; meshes only display it ----
let state;
function reset() {
  if (state) for (const c of state.cubes) scene.remove(c.mesh);
  state = { score: 0, time: CFG.roundSeconds, spawn: 0, cubes: [], over: false };
  document.getElementById("msg").style.display = "none";
}
function spawnCube() {
  const mesh = new THREE.Mesh(geo, mat);
  const c = { mesh, x: (Math.random() - 0.5) * 8, y: -4, vy: 3 + Math.random() * 2, spin: Math.random() * 3, life: 3 };
  mesh.userData.cube = c;
  scene.add(mesh); state.cubes.push(c);
}

// ---- input: pointer events cover mouse and touch ----
const ray = new THREE.Raycaster(), ndc = new THREE.Vector2();
renderer.domElement.addEventListener("pointerdown", (e) => {
  if (state.over) { reset(); return; }
  const r = renderer.domElement.getBoundingClientRect();
  ndc.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
  ray.setFromCamera(ndc, camera);
  const hit = ray.intersectObjects(state.cubes.map((c) => c.mesh))[0];
  if (hit) {
    const c = hit.object.userData.cube;
    c.life = 0; state.score++;
    if (state.score === CFG.target) { pet.move("happy"); pet.say(T("厉害！", "Nice!")); }
  }
});

function finish() {
  state.over = true;
  const win = state.score >= CFG.target;
  pet.end({ result: win ? "win" : "lose", summary: T(`点中 ${state.score} 个方块`, `Hit ${state.score} cubes`) });
  const m = document.getElementById("msg");
  m.textContent = T(win ? "你赢啦！点一下再来" : "差一点！点一下再来", win ? "You win! Tap to replay" : "So close! Tap to replay");
  m.style.display = "flex";
}

// ---- fixed-step simulation, clamped real delta ----
const STEP = 1 / 60;
let acc = 0;
function step(dt) {
  if (state.over) return;
  state.time -= dt;
  state.spawn -= dt;
  if (state.spawn <= 0 && state.cubes.length < CFG.maxCubes) { spawnCube(); state.spawn = CFG.spawnEvery; }
  for (const c of state.cubes) { c.vy -= 2.5 * dt; c.y += c.vy * dt; c.life -= dt; }
  state.cubes = state.cubes.filter((c) => { if (c.life > 0 && c.y > -6) return true; scene.remove(c.mesh); return false; });
  if (state.time <= 0) finish();
}
function render() {
  for (const c of state.cubes) { c.mesh.position.set(c.x, c.y, 0); c.mesh.rotation.y += c.spin * STEP; }
  document.getElementById("hud").textContent = T(`得分 ${state.score}/${CFG.target}  剩余 ${Math.ceil(Math.max(state.time, 0))}s`, `Score ${state.score}/${CFG.target}  ${Math.ceil(Math.max(state.time, 0))}s`);
  renderer.render(scene, camera);
}

const timer = new THREE.Timer();                          // THREE.Clock is deprecated
timer.connect(document);                                  // pauses while the page is hidden
reset();
renderer.setAnimationLoop((t) => {
  timer.update(t);
  acc += Math.min(timer.getDelta(), 0.1);                 // never simulate a huge jump
  while (acc >= STEP) { step(STEP); acc -= STEP; }
  render();
});

// test hooks: deterministic stepping + text state
window.advanceTime = (ms) => { for (let i = 0; i < Math.round(ms / (1000 * STEP)); i++) step(STEP); render(); };
window.render_game_to_text = () => JSON.stringify({ score: state.score, time: +state.time.toFixed(2), cubes: state.cubes.length, over: state.over });
pet.say(T("点那些蹦出来的方块！", "Tap the cubes as they pop up!"));
</script></body></html>
```

three.js habits for r187:

- Always use the import map above and `import … from "three"` /
  `"three/addons/…"`. Never mix two copies or versions of three.
- `THREE.Clock` is deprecated: use `THREE.Timer` (`timer.update(t)` each frame,
  `timer.getDelta()`). Use `renderer.setAnimationLoop(fn)` for the loop.
- `THREE.Geometry`, `outputEncoding`, `sRGBEncoding` are long gone: use
  `BufferGeometry` and `texture.colorSpace = THREE.SRGBColorSpace`.
- Start with standard materials (`MeshStandardMaterial`, `MeshToonMaterial` for a cute
  look) and simple lights. No custom shaders or post-processing unless the game is about
  them.
- Low-poly and few objects: aim for under ~100 draw calls and under ~100k triangles.
  Some owners' machines render WebGL in software. Use `InstancedMesh` for many copies.
- Put text and buttons in HTML over the canvas, not inside WebGL.
- Removing a mesh doesn't free GPU memory: `dispose()` geometries/materials/textures
  you made only for it. Reuse shared ones.
- Handle `webglcontextlost` (prevent default, tell the owner, or rebuild).

## Optional test hooks

If you can run a browser yourself, two hooks make the game checkable without looking
at it (skeleton C shows both):

- `window.render_game_to_text()` → a short JSON string of the current state (mode,
  score, time, key positions).
- `window.advanceTime(ms)` → steps the simulation in fixed increments, so a test can
  play deterministically.

## Before you ship

Go through this every time, and fix before saving:

- [ ] `game.json` is valid JSON, `width`/`height` match the code, `version` was raised,
      and it was written after every other file.
- [ ] Every script passes `node --check` (if `node` exists). For inline scripts,
      copy the `<script>` body to a temp file: `.js` for classic, `.mjs` for
      `type="module"`.
- [ ] Libraries load from `_lib/` with the exact pinned versions above; the import map
      comes **before** any module script.
- [ ] Background is transparent; colours come from `pet.info.theme`.
- [ ] Works with mouse only and with touch only; controls hint shown at the start.
- [ ] Movement uses clamped delta time; no `setInterval` game loop in Phaser.
- [ ] A full round can be won, lost, and restarted; the second round behaves exactly
      like the first.
- [ ] `pet.end` is called exactly once per round, with the result from the **owner's**
      side.
- [ ] `pet.say`/`pet.move` only at key moments.
- [ ] Texts exist in both `zh` and `en`.
- [ ] No `alert`, `prompt`, `window.open`, form submit, or `localStorage`.
- [ ] Folder stays under 20 MB and 400 files; no huge images or sounds.

## After making it

Reply with one `<pet>` block that invites your owner:
`{"say": "我做了个新游戏！", "game": {"id": "<id>", "say": "要不要来玩？"}}`.
If the client later reports errors from your game (including files the page asked for
but the folder does not have), fix the game and raise `version`.

