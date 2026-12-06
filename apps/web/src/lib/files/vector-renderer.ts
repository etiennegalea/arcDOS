import {
  BufferGeometry, CanvasTexture, Color, Float32BufferAttribute, LineBasicMaterial, LineSegments, Matrix4,
  PerspectiveCamera, Points, PointsMaterial, Scene, Vector2, Vector3, Vector4, WebGLRenderer
} from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { colorGroup, groupColor, type ColorMode, type Connection, type Point } from './vector-map';
import { createPointerRipple } from './vector-ripple';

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
  const links = new LineSegments(new BufferGeometry(), new LineBasicMaterial({
    color: '#b5cfff', transparent: true, opacity: 0.52, depthWrite: false
  }));
  const connections = new LineSegments(new BufferGeometry(), new LineBasicMaterial({
    color: '#b5cfff', transparent: true, opacity: 0.22, depthWrite: false
  }));
  const ripple = createPointerRipple();
  const objects = [connections, cloud, links, marker];
  for (const object of objects) {
    ripple.applyTo(object.material);
    object.frustumCulled = false;
  }
  connections.visible = false;
  const markerPosition = new Float32BufferAttribute(3, 3);
  const linkPositions = new Float32BufferAttribute(30, 3);
  marker.geometry.setAttribute('position', markerPosition);
  links.geometry.setAttribute('position', linkPositions);
  marker.geometry.setDrawRange(0, 0);
  links.geometry.setDrawRange(0, 0);
  connections.renderOrder = -1;
  marker.renderOrder = 2;
  links.renderOrder = 1;
  scene.add(...objects);
  const viewProjection = new Matrix4();
  const clipPoint = new Vector4();
  const pointer = new Vector2();
  const screenPoint = new Vector2();
  let points: Point[] = [];
  let connectedPairs: Connection[] | undefined;
  let pendingPick: PointerEvent | undefined;
  let pressed: { id: number; x: number; y: number } | undefined;
  let tween: { start: number; target: Vector3; fromTarget: Vector3; toCamera: Vector3; fromCamera: Vector3 } | undefined;
  let frame = 0;
  let hasFitted = false;

  function requestRender() {
    if (!frame) frame = requestAnimationFrame(render);
  }

  function render(now: number) {
    frame = 0;
    if (tween) {
      const progress = Math.min(1, (now - tween.start) / 460);
      const eased = 1 - (1 - progress) ** 3;
      controls.target.lerpVectors(tween.fromTarget, tween.target, eased);
      camera.position.lerpVectors(tween.fromCamera, tween.toCamera, eased);
      if (progress === 1) tween = undefined;
      else requestRender();
    }
    controls.update();
    if (ripple.advance(now)) requestRender();
    renderer.render(scene, camera);
    if (pendingPick) {
      onHover(pick(pendingPick));
      pendingPick = undefined;
    }
  }

  function fit() {
    tween = undefined;
    ripple.clear();
    cloud.geometry.computeBoundingSphere();
    const bounds = cloud.geometry.boundingSphere;
    const radius = Math.max(bounds?.radius ?? 0, 0.78);
    const angle = Math.atan(Math.tan(Math.PI / 8) * Math.min(camera.aspect, 1));
    const distance = radius / Math.sin(angle) * 1.12;
    controls.target.copy(bounds?.center ?? new Vector3());
    camera.position.copy(controls.target).add(new Vector3(0.13, 0.28, 1).setLength(distance));
    camera.far = Math.max(50, distance * 10);
    controls.maxDistance = distance * 4;
    camera.updateProjectionMatrix();
    controls.update();
    requestRender();
  }

  function resize() {
    const { clientWidth, clientHeight } = canvas;
    if (!clientWidth || !clientHeight) return;
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.setSize(clientWidth, clientHeight, false);
    ripple.resize(clientWidth, clientHeight);
    camera.aspect = clientWidth / clientHeight;
    camera.updateProjectionMatrix();
    if (!hasFitted) fit();
    requestRender();
  }

  function pick(event: PointerEvent, allowRestingHit = false) {
    const bounds = canvas.getBoundingClientRect();
    ripple.measure(event, bounds, pointer);
    camera.updateMatrixWorld();
    viewProjection.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    const radius = event.pointerType === 'touch' ? 14 : 7;
    const reach = radius + 14;
    let bestDistance = radius ** 2;
    let bestDepth = Infinity;
    let nearestRest = bestDistance;
    let hit = '';
    let restingHit = '';
    for (const point of points) {
      clipPoint.set(...point.position, 1).applyMatrix4(viewProjection);
      const { x, y, z, w } = clipPoint;
      if (w <= 0 || Math.abs(z) > w) continue;
      const sx = x / w * bounds.width / 2;
      const sy = y / w * bounds.height / 2;
      if (Math.abs(sx - pointer.x) > reach || Math.abs(sy - pointer.y) > reach) continue;
      if (allowRestingHit) {
        const distance = (sx - pointer.x) ** 2 + (sy - pointer.y) ** 2;
        if (distance < nearestRest) {
          nearestRest = distance;
          restingHit = point.id;
        }
      }
      screenPoint.set(sx, sy);
      ripple.displace(screenPoint);
      const distance = screenPoint.distanceToSquared(pointer);
      if (distance < bestDistance || (distance === bestDistance && w < bestDepth)) {
        bestDistance = distance;
        bestDepth = w;
        hit = point.id;
      }
    }
    return hit || restingHit;
  }

  function pointerDown(event: PointerEvent) {
    if (event.isPrimary && event.button === 0) pressed = { id: event.pointerId, x: event.clientX, y: event.clientY };
    tween = undefined;
    pendingPick = undefined;
    ripple.release();
    requestRender();
  }

  function pointerMove(event: PointerEvent) {
    if (!event.buttons && event.pointerType !== 'touch') {
      pendingPick = event;
      if (event.pointerType === 'mouse' && !reducedMotion.matches) ripple.move(event, canvas.getBoundingClientRect());
      requestRender();
    }
  }

  function pointerUp(event: PointerEvent) {
    if (pressed?.id !== event.pointerId) return;
    if (Math.hypot(event.clientX - pressed.x, event.clientY - pressed.y) < 5) {
      const id = pick(event, true);
      if (id) onSelect(id);
    }
    pressed = undefined;
  }

  function pointerLeave() {
    pendingPick = undefined;
    ripple.release();
    requestRender();
    onHover('');
  }

  function pointerCancel() {
    pressed = undefined;
    pointerLeave();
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
    if (reducedMotion.matches) ripple.clear();
    if (tween && reducedMotion.matches) {
      controls.target.copy(tween.target);
      camera.position.copy(tween.toCamera);
      tween = undefined;
    }
    requestRender();
  }

  const observer = new ResizeObserver(resize);
  observer.observe(canvas);
  controls.addEventListener('change', requestRender);
  reducedMotion.addEventListener('change', motionPreference);
  canvas.addEventListener('pointerdown', pointerDown);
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
        const coordinates = new Float32Array(pairs.length * 6);
        pairs.forEach(([source, target], index) => {
          coordinates.set(source.position, index * 6);
          coordinates.set(target.position, index * 6 + 3);
        });
        connections.geometry.dispose();
        connections.geometry = new BufferGeometry();
        connections.geometry.setAttribute('position', new Float32BufferAttribute(coordinates, 3));
        connectedPairs = pairs;
      }
      requestRender();
    },
    highlight(point: Point | undefined, neighbors: Point[]) {
      marker.geometry.setDrawRange(0, point ? 1 : 0);
      links.geometry.setDrawRange(0, point ? neighbors.length * 2 : 0);
      if (point) {
        markerPosition.setXYZ(0, ...point.position);
        markerPosition.needsUpdate = true;
        neighbors.forEach((neighbor, index) => {
          linkPositions.setXYZ(index * 2, ...point.position);
          linkPositions.setXYZ(index * 2 + 1, ...neighbor.position);
        });
        linkPositions.needsUpdate = true;
      }
      requestRender();
    },
    focus(point: Point) {
      const target = new Vector3(...point.position);
      const offset = camera.position.clone().sub(controls.target);
      const toCamera = target.clone().add(offset.setLength(Math.min(1.6, offset.length())));
      if (reducedMotion.matches) {
        controls.target.copy(target);
        camera.position.copy(toCamera);
      } else {
        tween = { start: performance.now(), target, fromTarget: controls.target.clone(), toCamera, fromCamera: camera.position.clone() };
      }
      requestRender();
    },
    reset: fit,
    dispose() {
      observer.disconnect();
      controls.removeEventListener('change', requestRender);
      controls.dispose();
      reducedMotion.removeEventListener('change', motionPreference);
      canvas.removeEventListener('pointerdown', pointerDown);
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
