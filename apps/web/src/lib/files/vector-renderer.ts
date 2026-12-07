import {
  BufferGeometry, CanvasTexture, Color, Float32BufferAttribute, LineSegments, Matrix4,
  PerspectiveCamera, Points, PointsMaterial, Scene, ShaderMaterial, Spherical, Vector3, Vector4, WebGLRenderer
} from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { colorGroup, groupColor, type ColorMode, type Connection, type Point } from './vector-map';

type CameraTransition = {
  start: number;
  fromTarget: Vector3;
  target: Vector3;
  from: Spherical;
  to: Spherical;
  offset: Vector3;
};

const rotationSpeed = 2 * Math.PI / 150;

export function createVectorRenderer(
  canvas: HTMLCanvasElement,
  onHover: (id: string) => void,
  onSelect: (id: string) => void,
  onUnavailable: () => void
) {
  const renderer = new WebGLRenderer({ canvas, alpha: true, antialias: true });
  const scene = new Scene();
  const camera = new PerspectiveCamera(45, 1, 0.01, 500);
  const controls = new OrbitControls(camera, canvas);
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  controls.dampingFactor = 0.1;
  controls.minDistance = 0.12;
  const dot = circleTexture(false);
  const ring = circleTexture(true);
  const cloud = new Points(new BufferGeometry(), new PointsMaterial({
    map: dot, size: 9, sizeAttenuation: false, vertexColors: true, alphaTest: 0.25, transparent: true
  }));
  const marker = new Points(new BufferGeometry(), new PointsMaterial({
    map: ring, size: 22, sizeAttenuation: false, alphaTest: 0.25, depthTest: false, transparent: true
  }));
  const glint = { value: 0 };
  const links = new LineSegments(strandGeometry(5), strandMaterial(0.52, glint));
  const connections = new LineSegments(strandGeometry(0), strandMaterial(0.22, glint));
  const objects = [connections, cloud, links, marker];
  marker.frustumCulled = links.frustumCulled = false;
  connections.visible = false;
  const markerPosition = new Float32BufferAttribute(3, 3);
  marker.geometry.setAttribute('position', markerPosition);
  marker.geometry.setDrawRange(0, 0);
  links.geometry.setDrawRange(0, 0);
  connections.renderOrder = -1;
  marker.renderOrder = 2;
  links.renderOrder = 1;
  scene.add(...objects);
  const viewProjection = new Matrix4();
  const clipPoint = new Vector4();
  let points: Point[] = [];
  let connectedPairs: Connection[] | undefined;
  let pendingPick: PointerEvent | undefined;
  let pressed: { id: number; x: number; y: number } | undefined;
  let tween: CameraTransition | undefined;
  let autoRotate = false;
  let pointerInside = false;
  let interacting = false;
  let lastRotationFrame: number | undefined;
  let frame = 0;
  let hasFitted = false;

  function requestRender() {
    if (!frame) frame = requestAnimationFrame(render);
  }

  function render(now: number) {
    frame = 0;
    if (tween) {
      const progress = Math.max(0, Math.min(1, (now - tween.start) / 500));
      if (progress === 1) finishTransition();
      else {
        const eased = progress * progress * (3 - 2 * progress);
        const { from, to } = tween;
        controls.target.lerpVectors(tween.fromTarget, tween.target, eased);
        camera.position.setFromSphericalCoords(
          from.radius + (to.radius - from.radius) * eased,
          from.phi + (to.phi - from.phi) * eased,
          from.theta + (to.theta - from.theta) * eased
        ).add(controls.target);
      }
    }
    const rotating = autoRotate && !reducedMotion.matches && !pointerInside && !interacting && !tween && points.length > 0;
    if (rotating && lastRotationFrame !== undefined) {
      const seconds = Math.min(0.05, (now - lastRotationFrame) / 1000);
      // Positive camera yaw gives the graph a clockwise turn when viewed from above.
      camera.position.sub(controls.target).applyAxisAngle(camera.up, seconds * rotationSpeed).add(controls.target);
    }
    lastRotationFrame = rotating ? now : undefined;
    if (tween || rotating) requestRender();
    controls.update();
    renderer.render(scene, camera);
    if (pendingPick) {
      onHover(pick(pendingPick));
      pendingPick = undefined;
    }
  }

  function finishTransition() {
    if (!tween) return;
    controls.target.copy(tween.target);
    camera.position.copy(tween.offset).add(tween.target);
    tween = undefined;
  }

  function moveCamera(target: Vector3, offset: Vector3, animate: boolean) {
    const fromTarget = controls.target.clone();
    const fromPosition = camera.position.clone();
    if (controls.enableDamping) {
      // Discard residual drag inertia before handing the camera to the transition.
      controls.enableDamping = false;
      controls.update();
      controls.enableDamping = true;
      controls.target.copy(fromTarget);
      camera.position.copy(fromPosition);
    }
    if (!animate || reducedMotion.matches) {
      tween = undefined;
      controls.target.copy(target);
      camera.position.copy(offset).add(target);
    } else {
      const from = new Spherical().setFromVector3(fromPosition.sub(fromTarget));
      const to = new Spherical().setFromVector3(offset);
      const azimuth = to.theta - from.theta;
      to.theta = from.theta + Math.atan2(Math.sin(azimuth), Math.cos(azimuth));
      tween = { start: performance.now(), fromTarget, target, from, to, offset };
    }
    requestRender();
  }

  function fit(animate = false) {
    cloud.geometry.computeBoundingSphere();
    const bounds = cloud.geometry.boundingSphere;
    const radius = Math.max(bounds?.radius ?? 0, 0.78);
    const angle = Math.atan(Math.tan(Math.PI / 8) * Math.min(camera.aspect, 1));
    const distance = radius / Math.sin(angle) * 1.12;
    camera.far = Math.max(50, distance * 10);
    controls.maxDistance = animate ? Math.max(distance * 4, camera.position.distanceTo(controls.target)) : distance * 4;
    camera.updateProjectionMatrix();
    moveCamera(bounds?.center.clone() ?? new Vector3(), new Vector3(0.13, 0.28, 1).setLength(distance), animate);
  }

  function resize() {
    const { clientWidth, clientHeight } = canvas;
    if (!clientWidth || !clientHeight) return;
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.setSize(clientWidth, clientHeight, false);
    camera.aspect = clientWidth / clientHeight;
    camera.updateProjectionMatrix();
    if (!hasFitted) fit();
    requestRender();
  }

  function pick(event: PointerEvent) {
    const bounds = canvas.getBoundingClientRect();
    const cursorX = event.clientX - bounds.left - bounds.width / 2;
    const cursorY = bounds.top + bounds.height / 2 - event.clientY;
    camera.updateMatrixWorld();
    viewProjection.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    const radius = event.pointerType === 'touch' ? 14 : 7;
    let bestDistance = radius ** 2;
    let bestDepth = Infinity;
    let hit = '';
    for (const point of points) {
      clipPoint.set(...point.position, 1).applyMatrix4(viewProjection);
      const { x, y, z, w } = clipPoint;
      if (w <= 0 || Math.abs(z) > w) continue;
      const sx = x / w * bounds.width / 2;
      const sy = y / w * bounds.height / 2;
      const distance = (sx - cursorX) ** 2 + (sy - cursorY) ** 2;
      if (distance < bestDistance || (distance === bestDistance && w < bestDepth)) {
        bestDistance = distance;
        bestDepth = w;
        hit = point.id;
      }
    }
    return hit;
  }

  function pointerDown(event: PointerEvent) {
    if (event.isPrimary && event.button === 0) pressed = { id: event.pointerId, x: event.clientX, y: event.clientY };
    tween = undefined;
    pendingPick = undefined;
  }

  function pointerEnter(event: PointerEvent) {
    if (event.pointerType === 'mouse') pointerInside = true;
  }

  function pointerMove(event: PointerEvent) {
    if (!event.buttons && event.pointerType !== 'touch') {
      pendingPick = event;
      requestRender();
    }
  }

  function pointerUp(event: PointerEvent) {
    if (pressed?.id !== event.pointerId) return;
    if (Math.hypot(event.clientX - pressed.x, event.clientY - pressed.y) < 5) {
      const id = pick(event);
      if (id) onSelect(id);
    }
    pressed = undefined;
  }

  function pointerLeave() {
    pendingPick = undefined;
    pointerInside = false;
    requestRender();
    onHover('');
  }

  function pointerCancel() {
    pressed = undefined;
    pointerLeave();
  }

  function beginInteraction() {
    interacting = true;
    tween = undefined;
  }

  function endInteraction() {
    interacting = false;
    requestRender();
  }

  function keydown(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey || !points.length) return;
    const step = Math.PI / 12;
    switch (event.key) {
      case 'ArrowLeft': controls.rotateLeft(step); break;
      case 'ArrowRight': controls.rotateLeft(-step); break;
      case 'ArrowUp': controls.rotateUp(step); break;
      case 'ArrowDown': controls.rotateUp(-step); break;
      case '+': case '=': controls.dollyIn(0.82); break;
      case '-': controls.dollyOut(0.82); break;
      default: return;
    }
    event.preventDefault();
    tween = undefined;
  }

  function contextLost(event: Event) {
    event.preventDefault();
    onUnavailable();
  }

  function motionPreference() {
    controls.enableDamping = !reducedMotion.matches;
    glint.value = reducedMotion.matches ? 0 : 1;
    if (reducedMotion.matches) finishTransition();
    requestRender();
  }

  const observer = new ResizeObserver(resize);
  observer.observe(canvas);
  controls.addEventListener('change', requestRender);
  controls.addEventListener('start', beginInteraction);
  controls.addEventListener('end', endInteraction);
  reducedMotion.addEventListener('change', motionPreference);
  canvas.addEventListener('pointerdown', pointerDown);
  canvas.addEventListener('pointerenter', pointerEnter);
  canvas.addEventListener('pointermove', pointerMove);
  canvas.addEventListener('pointerup', pointerUp);
  canvas.addEventListener('pointerleave', pointerLeave);
  canvas.addEventListener('pointercancel', pointerCancel);
  canvas.addEventListener('keydown', keydown);
  canvas.addEventListener('webglcontextlost', contextLost);
  motionPreference();
  resize();

  function setColors(mode: ColorMode) {
    const colors = new Map<string, Color>();
    const attribute = cloud.geometry.getAttribute('color') ?? new Float32BufferAttribute(points.length * 3, 3);
    points.forEach(({ file }, index) => {
      const group = colorGroup(file, mode);
      let color = colors.get(group);
      if (!color) {
        color = new Color(groupColor(group));
        colors.set(group, color);
      }
      attribute.setXYZ(index, color.r, color.g, color.b);
    });
    cloud.geometry.setAttribute('color', attribute);
    attribute.needsUpdate = true;
    requestRender();
  }

  return {
    setPoints(next: Point[], mode: ColorMode) {
      const previous = cloud.geometry;
      cloud.geometry = new BufferGeometry();
      cloud.geometry.setAttribute('position', new Float32BufferAttribute(next.flatMap(({ position }) => position), 3));
      points = next;
      setColors(mode);
      previous.dispose();
      if (!hasFitted && points.length) {
        fit();
        hasFitted = true;
      }
    },
    setColors,
    setConnections(pairs: Connection[] | undefined) {
      links.visible = pairs !== undefined;
      connections.visible = Boolean(pairs?.length);
      if (pairs && connectedPairs !== pairs) {
        connections.geometry.dispose();
        connections.geometry = strandGeometry(pairs.length);
        pairs.forEach(([source, target], index) => setStrand(connections.geometry, index, source, target));
        connectedPairs = pairs;
      }
      requestRender();
    },
    highlight(point: Point | undefined, neighbors: Point[]) {
      if (neighbors.length * 2 > links.geometry.getAttribute('position').count) {
        links.geometry.dispose();
        links.geometry = strandGeometry(neighbors.length);
      }
      marker.geometry.setDrawRange(0, point ? 1 : 0);
      links.geometry.setDrawRange(0, point ? neighbors.length * 2 : 0);
      if (point) {
        markerPosition.setXYZ(0, ...point.position);
        markerPosition.needsUpdate = true;
        neighbors.forEach((neighbor, index) => setStrand(links.geometry, index, point, neighbor));
        links.geometry.getAttribute('position').needsUpdate = true;
        links.geometry.getAttribute('strandEnd').needsUpdate = true;
      }
      requestRender();
    },
    focus(point: Point) {
      const target = new Vector3(...point.position);
      const offset = camera.position.clone().sub(controls.target);
      moveCamera(target, offset.setLength(Math.min(1.6, offset.length())), true);
    },
    reset() { fit(true); },
    setAutoRotate(enabled: boolean) {
      autoRotate = enabled;
      lastRotationFrame = undefined;
      requestRender();
    },
    dispose() {
      observer.disconnect();
      controls.removeEventListener('change', requestRender);
      controls.removeEventListener('start', beginInteraction);
      controls.removeEventListener('end', endInteraction);
      controls.dispose();
      reducedMotion.removeEventListener('change', motionPreference);
      canvas.removeEventListener('pointerdown', pointerDown);
      canvas.removeEventListener('pointerenter', pointerEnter);
      canvas.removeEventListener('pointermove', pointerMove);
      canvas.removeEventListener('pointerup', pointerUp);
      canvas.removeEventListener('pointerleave', pointerLeave);
      canvas.removeEventListener('pointercancel', pointerCancel);
      canvas.removeEventListener('keydown', keydown);
      canvas.removeEventListener('webglcontextlost', contextLost);
      cancelAnimationFrame(frame);
      for (const object of objects) {
        object.geometry.dispose();
        object.material.dispose();
      }
      dot.dispose();
      ring.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
    }
  };
}

function strandGeometry(count: number) {
  return new BufferGeometry()
    .setAttribute('position', new Float32BufferAttribute(count * 6, 3))
    .setAttribute('strandEnd', new Float32BufferAttribute(count * 6, 3));
}

function setStrand(geometry: BufferGeometry, index: number, source: Point, target: Point) {
  const positions = geometry.getAttribute('position');
  const ends = geometry.getAttribute('strandEnd');
  positions.setXYZ(index * 2, ...source.position);
  positions.setXYZ(index * 2 + 1, ...target.position);
  ends.setXYZ(index * 2, ...target.position);
  ends.setXYZ(index * 2 + 1, ...source.position);
}

function strandMaterial(opacity: number, glint: { value: number }) {
  return new ShaderMaterial({
    transparent: true,
    depthWrite: false,
    uniforms: { glint, ink: { value: new Color('#b5cfff') }, opacity: { value: opacity } },
    vertexShader: /* glsl */`
      uniform float glint;
      attribute vec3 strandEnd;
      varying float reflection;

      float silkHighlight(vec3 tangent, vec3 eye, vec3 light) {
        vec3 halfway = eye + light;
        float magnitude = length(halfway);
        float tilt = abs(dot(tangent, halfway)) / max(magnitude, 0.001);
        return (1.0 - smoothstep(0.0009, 0.0065, tilt)) * smoothstep(0.02, 0.15, magnitude);
      }

      void main() {
        vec3 tangent = mat3(modelMatrix) * (strandEnd - position);
        float strandLength = length(tangent);
        reflection = 0.0;
        if (glint > 0.0 && strandLength > 0.00001) {
          // Both ends use the same midpoint and the unsigned tangent angle.
          vec3 center = (modelMatrix * vec4((position + strandEnd) * 0.5, 1.0)).xyz;
          vec3 sightline = cameraPosition - center;
          vec3 eye = sightline / max(length(sightline), 0.001);
          vec3 axis = tangent / strandLength;
          reflection = max(
            silkHighlight(axis, eye, normalize(vec3(-0.26, -0.27, 0.93))),
            silkHighlight(axis, eye, normalize(vec3(0.62, -0.54, -0.57)))
          );
        }
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }
    `,
    fragmentShader: /* glsl */`
      uniform vec3 ink;
      uniform float opacity;
      varying float reflection;
      void main() {
        gl_FragColor = vec4(mix(ink, vec3(1.0), reflection), mix(opacity, 0.97, reflection));
        #include <colorspace_fragment>
      }
    `
  });
}

function circleTexture(ring: boolean) {
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 64;
  const context = canvas.getContext('2d')!;
  context.fillStyle = '#fff';
  context.strokeStyle = '#fff';
  context.lineWidth = 6;
  context.beginPath();
  context.arc(32, 32, ring ? 25 : 26, 0, 2 * Math.PI);
  if (ring) context.stroke();
  else context.fill();
  return new CanvasTexture(canvas);
}
