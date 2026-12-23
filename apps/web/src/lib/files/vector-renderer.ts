import {
  BufferGeometry, CanvasTexture, Color, Float32BufferAttribute, LineSegments, Matrix4,
  PerspectiveCamera, Points, PointsMaterial, Scene, ShaderMaterial, Spherical, Uint32BufferAttribute, Vector3, Vector4, WebGLRenderer
} from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import type { FileClient } from './client';
import { thumbnailMedia } from './thumbnail-frame';
import { colorGroup, groupColor, type ColorMode, type Connection, type Point } from './vector-map';
import { createVectorThumbnails, thumbnailSize, thumbnailSlots } from './vector-thumbnails';

type CameraTransition = {
  start: number;
  fromTarget: Vector3;
  target: Vector3;
  from: Spherical;
  to: Spherical;
  offset: Vector3;
};

const rotationSpeed = 2 * Math.PI / 150;
const thumbnailRotationInterval = 750;
const dotSize = 9;

export function createVectorRenderer(
  canvas: HTMLCanvasElement,
  onHover: (id: string) => void,
  onSelect: (id: string) => void,
  onUnavailable: () => void,
  onProject: (x: number, y: number, thumbnail: boolean) => void
) {
  const renderer = new WebGLRenderer({ canvas, alpha: true, antialias: true });
  const scene = new Scene();
  const thumbnails = createVectorThumbnails(scene, () => {
    dotsDirty = true;
    requestRender();
  });
  const camera = new PerspectiveCamera(45, 1, 0.01, 500);
  const controls = new OrbitControls(camera, canvas);
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  controls.dampingFactor = 0.1;
  controls.minDistance = 0.12;
  const dot = circleTexture(false);
  const ring = circleTexture(true);
  const cloud = new Points(new BufferGeometry(), new PointsMaterial({
    map: dot, size: dotSize, sizeAttenuation: false, vertexColors: true, alphaTest: 0.25, transparent: true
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
  let mediaPoints: Point[] = [];
  let hovering = false;
  let legendGroup: string | undefined;
  let groups: string[] = [];
  let highlighted: Point | undefined;
  let thumbnailLoader: FileClient | undefined;
  let thumbnailsEnabled = true;
  let thumbnailRefresh: number | undefined;
  let thumbnailsSampledAt = -Infinity;
  let dotsDirty = false;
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
    if (dotsDirty) updateDots();
    marker.visible = !hovering && (!highlighted || !thumbnails.has(highlighted.id));
    renderer.render(scene, camera);
    if (hovering && highlighted) {
      clipPoint.set(...highlighted.position, 1).applyMatrix4(camera.matrixWorldInverse).applyMatrix4(camera.projectionMatrix);
      const { x, y, z, w } = clipPoint;
      const visible = Math.abs(z) <= w && Math.abs(x) <= w && Math.abs(y) <= w;
      onProject(visible ? (1 + x / w) * 50 : -100, (1 - y / w) * 50, thumbnails.has(highlighted.id));
    }
    if (pendingPick) {
      onHover(pick(pendingPick));
      pendingPick = undefined;
    }
  }

  function updateDots() {
    dotsDirty = false;
    const index = cloud.geometry.getIndex();
    if (!index) return;
    let count = 0;
    points.forEach(({ id }, position) => {
      if (!thumbnails.has(id)) index.setX(count++, position);
    });
    cloud.geometry.setDrawRange(0, count);
    index.needsUpdate = true;
  }

  function scheduleThumbnails() {
    if (!thumbnailsEnabled || !thumbnailLoader || !mediaPoints.length || thumbnailRefresh !== undefined) return;
    thumbnailRefresh = window.setTimeout(() => {
      thumbnailRefresh = undefined;
      thumbnailsSampledAt = performance.now();
      const { clientWidth: width, clientHeight: height } = canvas;
      camera.updateMatrixWorld();
      viewProjection.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
      const candidates: Point[] = [];
      const slots: { x: number; y: number }[] = [];

      function place(point: Point) {
        clipPoint.set(...point.position, 1).applyMatrix4(viewProjection);
        const { x, y, z, w } = clipPoint;
        if (w <= 0 || Math.abs(z) > w || Math.abs(x) > w || Math.abs(y) > w) return;
        const sx = x / w * width / 2;
        const sy = y / w * height / 2;
        const spacing = thumbnailSize + 12;
        if (slots.some((slot) => Math.abs(slot.x - sx) < spacing && Math.abs(slot.y - sy) < spacing)) return;
        slots.push({ x: sx, y: sy });
        candidates.push(point);
      }

      if (highlighted?.file.entry && thumbnailMedia(highlighted.file.entry)) place(highlighted);
      for (const point of mediaPoints) {
        if (candidates.length === thumbnailSlots) break;
        if (point !== highlighted) place(point);
      }
      thumbnails.show(candidates);
    }, 140);
  }

  function cameraChanged() {
    if (lastRotationFrame === undefined || performance.now() - thumbnailsSampledAt >= thumbnailRotationInterval) scheduleThumbnails();
    requestRender();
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
    if (!cloud.geometry.boundingSphere) cloud.geometry.computeBoundingSphere();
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
    scheduleThumbnails();
    cameraChanged();
  }

  function pick(event: PointerEvent) {
    const bounds = canvas.getBoundingClientRect();
    const cursorX = event.clientX - bounds.left - bounds.width / 2;
    const cursorY = bounds.top + bounds.height / 2 - event.clientY;
    camera.updateMatrixWorld();
    viewProjection.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    const radius = event.pointerType === 'touch' ? 14 : 7;
    const halfThumbnail = thumbnailSize / 2;
    let bestDistance = Infinity;
    let bestDepth = Infinity;
    let hit = '';
    for (const point of points) {
      clipPoint.set(...point.position, 1).applyMatrix4(viewProjection);
      const { x, y, z, w } = clipPoint;
      if (w <= 0 || Math.abs(z) > w) continue;
      const sx = x / w * bounds.width / 2;
      const sy = y / w * bounds.height / 2;
      const dx = sx - cursorX;
      const dy = sy - cursorY;
      if (Math.max(Math.abs(dx), Math.abs(dy)) > halfThumbnail) continue;
      const distance = dx ** 2 + dy ** 2;
      if (distance > radius ** 2 && !thumbnails.has(point.id)) continue;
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
  controls.addEventListener('change', cameraChanged);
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
    const attribute = cloud.geometry.getAttribute('color') ?? new Float32BufferAttribute(points.length * 4, 4);
    groups = points.map(({ file }, index) => {
      const group = colorGroup(file, mode);
      let color = colors.get(group);
      if (!color) {
        color = new Color(groupColor(group, mode));
        colors.set(group, color);
      }
      attribute.setXYZW(index, color.r, color.g, color.b, legendGroup === undefined || group === legendGroup ? 1 : 0.32);
      return group;
    });
    cloud.geometry.setAttribute('color', attribute);
    attribute.needsUpdate = true;
    thumbnails.setColors(mode);
    requestRender();
  }

  return {
    setPoints(next: Point[], mode: ColorMode) {
      const previous = cloud.geometry;
      cloud.geometry = new BufferGeometry();
      const positions = new Float32BufferAttribute(next.length * 3, 3);
      mediaPoints = [];
      next.forEach(({ file, position }, index) => {
        positions.setXYZ(index, ...position);
        if (file.entry && thumbnailMedia(file.entry)) mediaPoints.push(next[index]);
      });
      cloud.geometry.setAttribute('position', positions);
      cloud.geometry.setIndex(new Uint32BufferAttribute(next.length, 1));
      dotsDirty = true;
      points = next;
      // Smaller dots cut overdraw in dense maps while leaving pointer hit targets intact.
      cloud.material.size = Math.max(3, dotSize * Math.sqrt(4000 / Math.max(4000, points.length)));
      thumbnails.show([]);
      scheduleThumbnails();
      setColors(mode);
      previous.dispose();
      if (!hasFitted && points.length) {
        fit();
        hasFitted = true;
      }
    },
    setColors,
    setLightCanvas(light: boolean) {
      marker.material.color.set(light ? '#263c5c' : '#ffffff');
      for (const { material } of [connections, links]) {
        material.uniforms.ink.value.set(light ? '#425c80' : '#b5cfff');
        material.uniforms.shine.value.set(light ? '#164d9f' : '#ffffff');
      }
      requestRender();
    },
    setThumbnailLoader(load: FileClient | undefined) {
      thumbnailLoader = load;
      clearTimeout(thumbnailRefresh);
      thumbnailRefresh = undefined;
      thumbnails.setLoader(load);
      scheduleThumbnails();
    },
    setThumbnailsEnabled(enabled: boolean) {
      if (thumbnailsEnabled === enabled) return;
      thumbnailsEnabled = enabled;
      if (enabled) {
        scheduleThumbnails();
      } else {
        clearTimeout(thumbnailRefresh);
        thumbnailRefresh = undefined;
        thumbnails.show([]);
      }
    },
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
    highlight(point: Point | undefined, neighbors: Point[], hover: boolean, group?: string) {
      if (group !== legendGroup) {
        legendGroup = group;
        const colors = cloud.geometry.getAttribute('color');
        groups.forEach((value, index) => colors.setW(index, group === undefined || value === group ? 1 : 0.32));
        colors.needsUpdate = true;
      }
      highlighted = point;
      hovering = hover && !!point;
      cloud.material.opacity = hovering ? 0.38 : 1;
      connections.material.uniforms.opacity.value = hovering || group !== undefined ? 0.12 : 0.22;
      thumbnails.setHighlighted(point?.id, hovering, group);
      scheduleThumbnails();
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
      controls.removeEventListener('change', cameraChanged);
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
      clearTimeout(thumbnailRefresh);
      thumbnails.dispose();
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
    .setAttribute('strandEnd', new Float32BufferAttribute(count * 8, 4));
}

function setStrand(geometry: BufferGeometry, index: number, source: Point, target: Point) {
  const positions = geometry.getAttribute('position');
  const ends = geometry.getAttribute('strandEnd');
  positions.setXYZ(index * 2, ...source.position);
  positions.setXYZ(index * 2 + 1, ...target.position);
  ends.setXYZW(index * 2, ...target.position, -1);
  ends.setXYZW(index * 2 + 1, ...source.position, 1);
}

function strandMaterial(opacity: number, glint: { value: number }) {
  return new ShaderMaterial({
    transparent: true,
    depthWrite: false,
    uniforms: {
      glint, ink: { value: new Color('#b5cfff') }, shine: { value: new Color('#ffffff') }, opacity: { value: opacity }
    },
    vertexShader: /* glsl */`
      uniform float glint;
      attribute vec4 strandEnd;
      varying vec2 keyReflection;
      varying vec2 fillReflection;

      vec2 silkReflection(vec3 tangent, vec3 eye, vec3 light) {
        vec3 halfway = eye + light;
        float magnitude = length(halfway);
        float tilt = dot(tangent, halfway) / max(magnitude, 0.001);
        // The sweep reverses when the light moves to the other side of the viewer.
        float side = 2.0 * smoothstep(-0.15, 0.15, cross(eye, light).y) - 1.0;
        return vec2(tilt + strandEnd.w * side * 0.0028, smoothstep(0.02, 0.15, magnitude));
      }

      void main() {
        vec3 tangent = mat3(modelMatrix) * (position - strandEnd.xyz) * strandEnd.w;
        float strandLength = length(tangent);
        keyReflection = fillReflection = vec2(0.0);
        if (glint > 0.0 && strandLength > 0.00001) {
          vec3 center = (modelMatrix * vec4((position + strandEnd.xyz) * 0.5, 1.0)).xyz;
          vec3 sightline = cameraPosition - center;
          vec3 eye = sightline / max(length(sightline), 0.001);
          vec3 axis = tangent / strandLength;
          keyReflection = silkReflection(axis, eye, normalize(vec3(-0.26, -0.27, 0.93)));
          fillReflection = silkReflection(axis, eye, normalize(vec3(0.62, -0.54, -0.57)));
        }
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }
    `,
    fragmentShader: /* glsl */`
      uniform vec3 ink;
      uniform vec3 shine;
      uniform float opacity;
      varying vec2 keyReflection;
      varying vec2 fillReflection;

      float silkHighlight(vec2 reflection) {
        return (1.0 - smoothstep(0.0009, 0.0065, abs(reflection.x))) * reflection.y;
      }

      void main() {
        float reflection = max(silkHighlight(keyReflection), silkHighlight(fillReflection));
        gl_FragColor = vec4(mix(ink, shine, reflection), mix(opacity, 0.97, reflection));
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
