// This element is shared by the ArcDOS entry screen and the Keycloak theme.
if (typeof window !== 'undefined') {
  const colors = ['52,184,158', '91,133,229', '152,112,224', '227,143,109'];

  class ArcDosFlow extends HTMLElement {
    /** @type {(() => void) | undefined} */
    stop;

    connectedCallback() {
      const canvas = document.createElement('canvas');
      const context = canvas.getContext('2d');
      if (!context) return;
      canvas.style.cssText = 'display:block;width:100%;height:100%';
      canvas.setAttribute('aria-hidden', 'true');
      this.replaceChildren(canvas);

      const motion = window.matchMedia('(prefers-reduced-motion: reduce)');
      let width = 0;
      let height = 0;
      let elapsed = 0;
      let previous = 0;
      let frame = 0;
      /** @type {{x: number, y: number, speed: number, length: number, color: string}[]} */
      let particles = [];

      /** @param {number} x @param {number} y */
      function heading(x, y) {
        return 2.8 * Math.sin(x / width * 9 + elapsed * 0.16)
          + 2.3 * Math.cos(y / height * 8 - elapsed * 0.12);
      }

      /** @param {number} step */
      function draw(step) {
        if (!width || !height || !context) return;
        elapsed += step;
        context.clearRect(0, 0, width, height);

        for (const particle of particles) {
          const angle = heading(particle.x, particle.y);
          const distance = particle.speed * step;
          particle.x += Math.cos(angle) * distance;
          particle.y += Math.sin(angle) * distance;
          const margin = 44;
          if (particle.x < -margin) particle.x = width + margin;
          if (particle.x > width + margin) particle.x = -margin;
          if (particle.y < -margin) particle.y = height + margin;
          if (particle.y > height + margin) particle.y = -margin;

          const { x, y, length, color } = particle;
          const midX = x - Math.cos(angle) * length / 2;
          const midY = y - Math.sin(angle) * length / 2;
          const tailAngle = heading(midX, midY);
          const tailX = midX - Math.cos(tailAngle) * length / 2;
          const tailY = midY - Math.sin(tailAngle) * length / 2;
          const trail = context.createLinearGradient(tailX, tailY, x, y);
          trail.addColorStop(0, `rgba(${color},0)`);
          trail.addColorStop(1, `rgba(${color},0.68)`);
          context.strokeStyle = trail;
          context.beginPath();
          context.moveTo(tailX, tailY);
          context.quadraticCurveTo(midX, midY, x, y);
          context.stroke();

          context.fillStyle = `rgba(${color},0.16)`;
          context.beginPath();
          context.arc(x, y, 2.6, 0, 2 * Math.PI);
          context.fill();
        }
      }

      /** @param {number} now */
      function tick(now) {
        if (now - previous >= 30) {
          draw(previous ? Math.min((now - previous) / 1000, 0.05) : 0);
          previous = now;
        }
        frame = requestAnimationFrame(tick);
      }

      function syncMotion() {
        cancelAnimationFrame(frame);
        previous = 0;
        if (!motion.matches && !document.hidden) frame = requestAnimationFrame(tick);
      }

      const resize = new ResizeObserver(([entry]) => {
        ({ width, height } = entry.contentRect);
        if (!width || !height) return;
        const area = width * height;
        const scale = Math.min(window.devicePixelRatio || 1, 1.5, Math.sqrt(3_000_000 / area));
        canvas.width = Math.ceil(width * scale);
        canvas.height = Math.ceil(height * scale);
        context.setTransform(scale, 0, 0, scale, 0, 0);
        context.lineWidth = 1.5;
        context.lineCap = 'round';
        particles = Array.from({ length: Math.round(Math.max(50, Math.min(230, area / 4400))) }, (_, index) => ({
          x: Math.random() * width,
          y: Math.random() * height,
          speed: 15 + Math.random() * 27,
          length: 10 + Math.random() * 28,
          color: colors[index % colors.length]
        }));
        draw(0);
      });
      resize.observe(this);
      motion.addEventListener('change', syncMotion);
      document.addEventListener('visibilitychange', syncMotion);
      syncMotion();
      this.stop = () => {
        cancelAnimationFrame(frame);
        resize.disconnect();
        motion.removeEventListener('change', syncMotion);
        document.removeEventListener('visibilitychange', syncMotion);
      };
    }

    disconnectedCallback() {
      this.stop?.();
      this.stop = undefined;
    }
  }

  customElements.define('arcdos-flow', ArcDosFlow);

  function mountKeycloakFlow() {
    document.getElementById('keycloak-bg')?.prepend(document.createElement('arcdos-flow'));
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mountKeycloakFlow, { once: true });
  else mountKeycloakFlow();
}
