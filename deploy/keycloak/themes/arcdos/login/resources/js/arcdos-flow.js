// The web app and the Keycloak theme load these elements from the same source.
if (typeof window !== 'undefined') {
  const colors = ['#58d1bb', '#739cf6', '#b08df1', '#f1a982'];
  const trailSamples = 13;
  const currentSpeed = 104;
  const trailOpacity = [0.1, 0.28, 0.59];
  const eddies = [
    [0.13, 0.22, 0.37, 2.9], [0.33, 0.83, 0.49, -2.7],
    [0.57, 0.08, 0.41, -2.5], [0.76, 0.64, 0.46, 2.9], [1.01, 0.28, 0.36, -3.2]
  ];

  /** @typedef {{x: number, y: number}} Point */
  /** @typedef {{columns: number, rows: number, cellWidth: number, cellHeight: number,
   *  vx: Float32Array, vy: Float32Array}} Current */

  /** @param {Current} current @param {Point} particle @param {number} distance */
  function followCurrent(current, particle, distance) {
    const gx = Math.max(0, Math.min(current.columns - 1.001, particle.x / current.cellWidth));
    const gy = Math.max(0, Math.min(current.rows - 1.001, particle.y / current.cellHeight));
    const col = Math.floor(gx);
    const row = Math.floor(gy);
    const top = row * current.columns + col;
    const bottom = top + current.columns;
    const fx = gx - col;
    const fy = gy - row;
    const { vx, vy } = current;
    const topX = vx[top] + (vx[top + 1] - vx[top]) * fx;
    const topY = vy[top] + (vy[top + 1] - vy[top]) * fx;
    const bottomX = vx[bottom] + (vx[bottom + 1] - vx[bottom]) * fx;
    const bottomY = vy[bottom] + (vy[bottom + 1] - vy[bottom]) * fx;
    const dx = topX + (bottomX - topX) * fy;
    const dy = topY + (bottomY - topY) * fy;
    const step = distance / Math.sqrt(Math.max(0.004, dx * dx + dy * dy));
    particle.x += dx * step;
    particle.y += dy * step;
  }

  /** @param {number} width @param {number} height */
  function createCurrent(width, height) {
    const columns = Math.ceil(width / 30) + 1;
    const rows = Math.ceil(height / 30) + 1;
    const cellWidth = width / (columns - 1);
    const cellHeight = height / (rows - 1);
    const baseX = new Float32Array(columns * rows);
    const baseY = new Float32Array(columns * rows);
    const columnOffsets = new Float32Array(columns);
    const columnFalloff = new Float32Array(columns);
    const current = { columns, rows, cellWidth, cellHeight, vx: new Float32Array(baseX.length), vy: new Float32Array(baseY.length) };

    const targetCount = Math.max(125, Math.min(1150, width * height / 1390));
    const seedColumns = Math.max(1, Math.round(Math.sqrt(targetCount * width / height)));
    const seedRows = Math.ceil(targetCount / seedColumns);
    const xs = new Float32Array(seedColumns * seedRows * trailSamples);
    const ys = new Float32Array(xs.length);
    let head = 0;
    let time = 0;
    let fieldTime = -1;
    /** @type {Point | undefined} */
    let appliedPointer;

    /** @param {Point | undefined} pointer */
    function updateVelocity(pointer) {
      const refresh = time - fieldTime >= 0.14;
      if (refresh) {
        fieldTime = time;
        const extent = Math.min(width, height);
        baseX.fill(0.46);
        baseY.fill(-0.22);
        for (let index = 0; index < eddies.length; index += 1) {
          const [x, y, radius, turn] = eddies[index];
          const centerX = width * x + extent * 0.04 * Math.sin(time * 0.23 + index * 2);
          const centerY = height * y + extent * 0.06 * Math.cos(time * 0.28 + index);
          const inverseRadius = 1 / (extent * radius);
          // Reuse each axis's exponential falloff across the grid.
          for (let col = 0; col < columns; col += 1) {
            const dx = (col * cellWidth - centerX) * inverseRadius;
            columnOffsets[col] = dx;
            columnFalloff[col] = Math.exp(-dx * dx);
          }
          for (let row = 0; row < rows; row += 1) {
            const dy = (row * cellHeight - centerY) * inverseRadius;
            const rowFalloff = turn * Math.exp(-dy * dy);
            const start = row * columns;
            for (let col = 0; col < columns; col += 1) {
              const rotation = rowFalloff * columnFalloff[col];
              baseX[start + col] -= dy * rotation;
              baseY[start + col] += columnOffsets[col] * rotation;
            }
          }
        }
      }

      if (!refresh && pointer === appliedPointer) return;
      current.vx.set(baseX);
      current.vy.set(baseY);
      appliedPointer = pointer;
      if (!pointer) return;
      // Bend the shared current near the pointer. Every dot samples the same field.
      const radius = Math.max(96, Math.min(190, Math.min(width, height) * 0.24));
      const firstCol = Math.max(0, Math.floor((pointer.x - radius) / cellWidth));
      const lastCol = Math.min(columns - 1, Math.ceil((pointer.x + radius) / cellWidth));
      const firstRow = Math.max(0, Math.floor((pointer.y - radius) / cellHeight));
      const lastRow = Math.min(rows - 1, Math.ceil((pointer.y + radius) / cellHeight));
      for (let row = firstRow; row <= lastRow; row += 1) {
        for (let col = firstCol; col <= lastCol; col += 1) {
          const x = (col * cellWidth - pointer.x) / radius;
          const y = (row * cellHeight - pointer.y) / radius;
          const fade = Math.max(0, 1 - x * x - y * y);
          const turn = 5.2 * fade * fade;
          const index = row * columns + col;
          current.vx[index] -= y * turn;
          current.vy[index] += x * turn;
        }
      }
    }

    /** @param {Point} particle @param {number} offset */
    function seedTrail(particle, offset) {
      const upstream = { ...particle };
      for (let age = 0; age < trailSamples; age += 1) {
        const sample = offset + (head + trailSamples - age) % trailSamples;
        xs[sample] = upstream.x;
        ys[sample] = upstream.y;
        followCurrent(current, upstream, -currentSpeed / 30);
      }
    }

    updateVelocity(undefined);
    const particles = Array.from({ length: seedColumns * seedRows }, (_, index) => {
      const particle = {
        x: (index % seedColumns + Math.random()) * width / seedColumns,
        y: (Math.floor(index / seedColumns) + Math.random()) * height / seedRows,
        life: 4 + Math.random() * 18,
        offset: index * trailSamples,
        color: Math.floor(Math.random() * colors.length)
      };
      seedTrail(particle, particle.offset);
      return particle;
    });

    /** @param {CanvasRenderingContext2D} context @param {number} dt @param {Point | undefined} pointer */
    return function drawCurrent(context, dt, pointer) {
      if (dt) {
        time += dt;
        updateVelocity(pointer);
        head = (head + 1) % trailSamples;
        for (const particle of particles) {
          followCurrent(current, particle, currentSpeed * dt);
          particle.life -= dt;
          const { x, y, offset } = particle;
          if (particle.life <= 0 || x < -55 || x > width + 55 || y < -55 || y > height + 55) {
            particle.x = Math.random() * width;
            particle.y = Math.random() * height;
            particle.life = 10 + Math.random() * 14;
            xs.fill(particle.x, offset, offset + trailSamples);
            ys.fill(particle.y, offset, offset + trailSamples);
          } else {
            xs[offset + head] = x;
            ys[offset + head] = y;
          }
        }
      }

      const paths = colors.map(() => [new Path2D(), new Path2D(), new Path2D()]);
      context.lineWidth = 2.1;
      for (let part = 0; part < trailOpacity.length; part += 1) {
        const start = (head + trailSamples - 12 + part * 4) % trailSamples;
        const mid = (start + 2) % trailSamples;
        const end = (start + 4) % trailSamples;
        for (const { offset, color } of particles) {
          const path = paths[color][part];
          path.moveTo(xs[offset + start], ys[offset + start]);
          path.quadraticCurveTo(xs[offset + mid], ys[offset + mid], xs[offset + end], ys[offset + end]);
        }

        // A single width and a graduated opacity read as a continuous streak.
        context.globalAlpha = trailOpacity[part];
        for (let color = 0; color < colors.length; color += 1) {
          context.strokeStyle = colors[color];
          context.stroke(paths[color][part]);
        }
      }
      context.globalAlpha = 1;
    };
  }

  class ArcDosFlow extends HTMLElement {
    /** @type {(() => void) | undefined} */
    stop;

    connectedCallback() {
      const canvas = document.createElement('canvas');
      const context = canvas.getContext('2d');
      if (!context) return;
      canvas.style.cssText = 'display:block;width:100%;height:100%;pointer-events:none';
      canvas.setAttribute('aria-hidden', 'true');
      this.replaceChildren(canvas);

      const pointerTarget = this.parentElement;
      const motion = window.matchMedia('(prefers-reduced-motion: reduce)');
      let width = 0;
      let height = 0;
      let previous = 0;
      let frame = 0;
      /** @type {Point | undefined} */
      let pointer;
      /** @type {ReturnType<typeof createCurrent> | undefined} */
      let drawCurrent;

      /** @param {number} step */
      const draw = (step) => {
        context.clearRect(0, 0, width, height);
        drawCurrent?.(context, Math.min(step, 0.05), pointer);
      };

      /** @param {number} now */
      function tick(now) {
        if (now - previous >= 30) {
          draw(previous ? (now - previous) / 1000 : 0);
          previous = now;
        }
        frame = requestAnimationFrame(tick);
      }

      function syncMotion() {
        cancelAnimationFrame(frame);
        previous = 0;
        pointer = undefined;
        if (width && height && !motion.matches && !document.hidden) frame = requestAnimationFrame(tick);
      }

      /** @param {PointerEvent} event */
      const trackPointer = (event) => {
        if (event.pointerType === 'touch' || motion.matches) return;
        const bounds = this.getBoundingClientRect();
        pointer = { x: event.clientX - bounds.left, y: event.clientY - bounds.top };
      };
      const clearPointer = () => { pointer = undefined; };

      const resize = new ResizeObserver(([entry]) => {
        ({ width, height } = entry.contentRect);
        if (width && height) {
          const area = width * height;
          const scale = Math.min(window.devicePixelRatio || 1, 1.25, Math.sqrt(1_600_000 / area));
          canvas.width = Math.ceil(width * scale);
          canvas.height = Math.ceil(height * scale);
          context.setTransform(scale, 0, 0, scale, 0, 0);
          context.lineCap = 'round';

          drawCurrent = createCurrent(width, height);
          draw(0);
        }
        syncMotion();
      });
      resize.observe(this);
      pointerTarget?.addEventListener('pointermove', trackPointer, { passive: true });
      pointerTarget?.addEventListener('pointerleave', clearPointer);
      pointerTarget?.addEventListener('pointercancel', clearPointer);
      motion.addEventListener('change', syncMotion);
      document.addEventListener('visibilitychange', syncMotion);
      this.stop = () => {
        cancelAnimationFrame(frame);
        resize.disconnect();
        pointerTarget?.removeEventListener('pointermove', trackPointer);
        pointerTarget?.removeEventListener('pointerleave', clearPointer);
        pointerTarget?.removeEventListener('pointercancel', clearPointer);
        motion.removeEventListener('change', syncMotion);
        document.removeEventListener('visibilitychange', syncMotion);
      };
    }

    disconnectedCallback() {
      this.stop?.();
      this.stop = undefined;
    }
  }

  const facets = [
    ['0,0 27,0 18,16 0,22', '#9ceee1', '#369996'],
    ['27,0 53,0 39,19 18,16', '#abe9fa', '#589bc3'],
    ['53,0 64,0 64,15 39,19', '#c4b8ff', '#6359af'],
    ['0,22 18,16 24,36 0,47', '#48cdb1', '#237075'],
    ['18,16 39,19 24,36', '#ffe29d', '#d38c49'],
    ['39,19 64,15 46,35', '#82adff', '#3c509a'],
    ['64,15 64,38 46,35', '#dcb7f7', '#8150a0'],
    ['39,19 46,35 24,36', '#96e9db', '#419aa3'],
    ['0,47 24,36 28,64 0,64', '#68a4ec', '#304b83'],
    ['24,36 46,35 43,53 28,64', '#aca7f2', '#5c4c9f'],
    ['46,35 64,38 64,54 43,53', '#f4bc9b', '#a96270'],
    ['28,64 43,53 55,64', '#83baff', '#467ab6'],
    ['43,53 64,54 64,64 55,64', '#b0acf3', '#5c5aab']
  ];
  let glassCount = 0;

  /** @template {keyof SVGElementTagNameMap} Tag @param {Tag} tag @param {Record<string, string>} attributes */
  function svgNode(tag, attributes) {
    const node = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
    return node;
  }

  class ArcDosGlass extends HTMLElement {
    static observedAttributes = ['data-busy'];

    /** @type {Animation[]} */
    shimmer = [];
    /** @type {(() => void) | undefined} */
    stop;

    attributeChangedCallback() {
      for (const animation of this.shimmer) animation.updatePlaybackRate(this.dataset.busy === 'true' ? 1.8 : 1);
    }

    connectedCallback() {
      const id = `arcdos-glass-${glassCount++}`;
      const svg = svgNode('svg', { viewBox: '0 0 64 64', width: '100%', height: '100%', focusable: 'false' });
      svg.style.display = 'block';
      const definitions = svgNode('defs', {});
      const light = svgNode('linearGradient', { id: `${id}-reflection`, x2: '90%', y2: '100%' });
      light.append(svgNode('stop', { 'stop-color': '#fff9df', 'stop-opacity': '0.9' }),
        svgNode('stop', { offset: '0.36', 'stop-color': '#f4fbff', 'stop-opacity': '0.45' }),
        svgNode('stop', { offset: '1', 'stop-color': '#e5f3ff', 'stop-opacity': '0.12' }));
      definitions.append(light);
      svg.append(definitions);

      const motion = window.matchMedia('(prefers-reduced-motion: reduce)');
      const highlights = facets.map(([points, bright, dark], index) => {
        const tint = svgNode('linearGradient', { id: `${id}-${index}`, x2: '80%', y2: '100%' });
        tint.append(svgNode('stop', { 'stop-color': bright }), svgNode('stop', { offset: '1', 'stop-color': dark }));
        definitions.append(tint);

        const pane = svgNode('polygon', { points, fill: `url(#${id}-${index})`, stroke: '#141a29',
          'stroke-width': '2.5', 'stroke-linejoin': 'round', 'data-glass-pane': '' });
        const reflection = svgNode('polygon', { points, fill: `url(#${id}-reflection)`, opacity: '0.09', 'pointer-events': 'none' });
        const highlight = svgNode('polygon', { points, fill: `url(#${id}-reflection)`,
          'pointer-events': 'none', 'data-glass-highlight': '' });
        highlight.style.opacity = '0';
        pane.addEventListener('pointerenter', (event) => {
          if (event.pointerType !== 'touch') highlight.style.opacity = '0.84';
        });
        pane.addEventListener('pointerleave', () => { highlight.style.opacity = '0'; });
        svg.append(pane, reflection, highlight);

        this.shimmer.push(reflection.animate([
          { opacity: 0.07 }, { opacity: 0.32, offset: 0.24 }, { opacity: 0.09, offset: 0.57 }, { opacity: 0.07 }
        ], { duration: 5400 + index % 4 * 850, delay: -index * 730, iterations: Infinity, easing: 'ease-in-out' }));
        return highlight;
      });

      svg.append(svgNode('rect', { x: '1', y: '1', width: '62', height: '62', rx: '18',
        fill: 'none', stroke: '#d8eaff', 'stroke-opacity': '0.33', 'pointer-events': 'none' }));
      this.replaceChildren(svg);

      const syncMotion = () => {
        for (const highlight of highlights) highlight.style.transition = motion.matches ? 'none' : 'opacity 150ms ease-out';
        for (const animation of this.shimmer) {
          if (motion.matches) animation.cancel();
          else animation.play();
        }
      };
      syncMotion();
      this.attributeChangedCallback();
      motion.addEventListener('change', syncMotion);
      this.stop = () => motion.removeEventListener('change', syncMotion);
    }

    disconnectedCallback() {
      this.stop?.();
      this.stop = undefined;
      for (const animation of this.shimmer) animation.cancel();
      this.shimmer = [];
    }
  }

  customElements.define('arcdos-flow', ArcDosFlow);
  customElements.define('arcdos-glass', ArcDosGlass);

  function mountKeycloakFlow() {
    document.getElementById('keycloak-bg')?.prepend(document.createElement('arcdos-flow'));
    const header = document.querySelector('#keycloak-bg #kc-header-wrapper');
    if (header) {
      const mark = document.createElement('arcdos-glass');
      mark.setAttribute('aria-hidden', 'true');
      header.prepend(mark);
    }
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mountKeycloakFlow, { once: true });
  else mountKeycloakFlow();
}
