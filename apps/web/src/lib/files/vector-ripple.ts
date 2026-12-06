import { type Material, Vector2, Vector4 } from 'three';

// Each layer follows the mouse at a different speed, leaving a short wake.
const layers = [
  { radius: 68, strength: 52, response: 45 },
  { radius: 90, strength: 26, response: 115 },
  { radius: 112, strength: 12, response: 190 }
];

export function createPointerRipple() {
  const viewport = new Vector2(1, 1);
  const cursor = new Vector2();
  const waves = layers.map(({ radius }) => new Vector4(0, 0, radius, 0));
  let active = false;
  let previousFrame: number | undefined;

  function measure(event: PointerEvent, bounds: DOMRect, position: Vector2) {
    return position.set(event.clientX - bounds.left - bounds.width / 2, bounds.height / 2 - (event.clientY - bounds.top));
  }

  return {
    applyTo(material: Material) {
      material.onBeforeCompile = (shader) => {
        shader.uniforms.rippleViewport = { value: viewport };
        shader.uniforms.rippleWaves = { value: waves };
        shader.vertexShader = /* glsl */`
          uniform vec2 rippleViewport;
          uniform vec4 rippleWaves[${layers.length}];
        ` + shader.vertexShader.replace('#include <project_vertex>', /* glsl */`
          #include <project_vertex>
          if (gl_Position.w > 0.0 && (${layers.map((_, index) => `rippleWaves[${index}].w`).join(' + ')}) > 0.0) {
            vec2 screenPoint = gl_Position.xy / gl_Position.w * rippleViewport;
            vec2 drift = vec2(0.0);
            for (int i = 0; i < ${layers.length}; i++) {
              vec4 wave = rippleWaves[i];
              vec2 delta = (screenPoint - wave.xy) / wave.z;
              float falloff = max(0.0, 1.0 - length(delta));
              drift += delta * (falloff * falloff * wave.w);
            }
            gl_Position.xy += drift / rippleViewport * gl_Position.w;
          }
        `);
      };
    },
    resize(width: number, height: number) {
      viewport.set(width / 2, height / 2);
    },
    measure,
    move(event: PointerEvent, bounds: DOMRect) {
      measure(event, bounds, cursor);
      if (!waves.some((wave) => wave.w)) {
        for (const wave of waves) {
          wave.x = cursor.x;
          wave.y = cursor.y;
        }
      }
      active = true;
    },
    release() { active = false; },
    clear() {
      active = false;
      previousFrame = undefined;
      for (const wave of waves) wave.w = 0;
    },
    advance(now: number) {
      const elapsed = Math.min(50, now - (previousFrame ?? now - 16));
      let moving = false;
      for (const [index, wave] of waves.entries()) {
        const { response, strength } = layers[index];
        const strengthTarget = active ? strength : 0;
        const strengthStep = 1 - Math.exp(-elapsed / (active ? 55 : response + 35));
        wave.w += (strengthTarget - wave.w) * strengthStep;
        if (Math.abs(strengthTarget - wave.w) < 0.15) wave.w = strengthTarget;
        else moving = true;
        if (active) {
          const follow = 1 - Math.exp(-elapsed / response);
          wave.x += (cursor.x - wave.x) * follow;
          wave.y += (cursor.y - wave.y) * follow;
          if (Math.abs(cursor.x - wave.x) + Math.abs(cursor.y - wave.y) < 0.25) {
            wave.x = cursor.x;
            wave.y = cursor.y;
          } else moving = true;
        }
      }
      previousFrame = moving ? now : undefined;
      return moving;
    },
    displace(position: Vector2) {
      // Match the vertex shader so the visible dots remain clickable as they drift.
      if (!waves.some((wave) => wave.w)) return;
      const { x, y } = position;
      for (const wave of waves) {
        const dx = (x - wave.x) / wave.z;
        const dy = (y - wave.y) / wave.z;
        const falloff = Math.max(0, 1 - Math.hypot(dx, dy));
        const push = falloff * falloff * wave.w;
        position.x += dx * push;
        position.y += dy * push;
      }
    }
  };
}
