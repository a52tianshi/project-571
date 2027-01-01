struct U {
  eye: vec4f,    // w = 近平面
  right: vec4f,  // w = 横向焦距
  up: vec4f,     // w = 纵向焦距
  fwd: vec4f,    // w = 秒
  sun: vec4f,    // w = 白天 1、黑夜 0
  map: vec4f,    // 宽、高（像素）、一格几像素、盯着的地方一格几个点
  view: vec4f,   // 宽、高（像素）、盯着的地方多远、一个点几像素
  spare: vec4f,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var tall: texture_2d<f32>;
@group(0) @binding(2) var color: texture_2d<f32>;
@group(0) @binding(3) var form: texture_2d<f32>;
@group(0) @binding(4) var county: texture_2d<u32>;
@group(0) @binding(5) var dye: texture_2d<u32>;
@group(0) @binding(6) var smp: sampler;

struct Land { @builtin(position) pos: vec4f, @location(0) p: vec3f, @location(1) away: f32 }

fn height(q: vec2f, lod: i32) -> f32 {
  let size = vec2i(textureDimensions(tall, lod));
  let s = q / f32(1 << u32(lod)) - 0.5;
  let i = vec2i(floor(s)); let f = s - floor(s);
  let a = textureLoad(tall, clamp(i, vec2i(0), size - 1), lod).r;
  let b = textureLoad(tall, clamp(i + vec2i(1, 0), vec2i(0), size - 1), lod).r;
  let c = textureLoad(tall, clamp(i + vec2i(0, 1), vec2i(0), size - 1), lod).r;
  let d = textureLoad(tall, clamp(i + vec2i(1, 1), vec2i(0), size - 1), lod).r;
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

@vertex fn vs_land(@builtin(vertex_index) n: u32, @location(0) patch_: vec4f) -> Land {
  let quad = n / 6u; let k = n % 6u;
  let corner = vec2f(f32(k == 1u || k == 3u || k == 4u), f32(k == 2u || k == 4u || k == 5u));
  let g = vec2f(f32(quad % 66u), f32(quad / 66u)) + corner - 1.0;
  let in_ = clamp(g, vec2f(0.0), vec2f(64.0));
  let q = min(patch_.xy + in_ * patch_.z, u.map.xy);
  var z = height(q, i32(patch_.w));
  if (any(g != in_)) { z -= 0.35 * patch_.z + 0.3; }   // 裙边：挡住粗细网格之间的缝
  let p = vec3f(q / u.map.z, z);
  let v = p - u.eye.xyz;
  let w = dot(v, u.fwd.xyz);
  var o: Land;
  o.pos = vec4f(dot(v, u.right.xyz) * u.right.w, dot(v, u.up.xyz) * u.up.w, u.eye.w, w);
  o.p = p; o.away = w;
  return o;
}

fn hash(p: vec2f) -> f32 { return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453); }
fn noise(p: vec2f) -> f32 {
  let i = floor(p); let f = fract(p); let s = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash(i), hash(i + vec2f(1.0, 0.0)), s.x), mix(hash(i + vec2f(0.0, 1.0)), hash(i + vec2f(1.0, 1.0)), s.x), s.y);
}
fn fbm(p: vec2f) -> f32 { return noise(p) * 0.55 + noise(p * 2.13 + 7.1) * 0.28 + noise(p * 4.31 + 3.7) * 0.17; }

// 第 k 个县：势力、军阀的编号
fn ids(k: u32) -> vec2u { let v = textureLoad(dye, vec2i(i32(k), 1), 0); return v.xz + v.yw * 256u; }
fn haze() -> vec3f { return mix(vec3f(0.035, 0.05, 0.085), vec3f(0.56, 0.63, 0.67), u.sun.w); }
fn sky(ray: vec3f) -> vec3f {
  let h = clamp(ray.z, 0.0, 1.0);
  let top = mix(vec3f(0.01, 0.015, 0.04), vec3f(0.28, 0.45, 0.66), u.sun.w);
  return mix(haze(), top, 1.0 - exp(-h * 5.0));
}

fn who(q: vec2f) -> u32 {
  let i = vec2i(floor(q));
  if (any(i < vec2i(0)) || any(i >= vec2i(u.map.xy))) { return 0u; }
  return textureLoad(county, i, 0).r;
}
// 以 r 为半径转一圈：旁边是别的势力、别的军阀、别的县的各占几成
fn around(q: vec2f, id: u32, me: vec2u, r: f32) -> vec3f {
  var n = vec3f(0.0);
  for (var i = 0; i < 10; i++) {
    let a = f32(i) * 0.6283185 + 0.3;
    let k = who(q + vec2f(cos(a), sin(a)) * r);
    if (k != 0u && k != id) {
      let o = ids(k);
      n += vec3f(f32(o.x != me.x), f32(any(o != me)), 1.0);
    }
  }
  return n / 10.0;
}

@fragment fn fs_land(v: Land) -> @location(0) vec4f {
  let q = v.p.xy * u.map.z;
  let uv = q / u.map.xy;
  let c = textureSample(color, smp, uv);
  let m = textureSample(form, smp, uv);
  let far_water = textureSampleLevel(color, smp, uv, 5.0).a;
  let ray = normalize(v.p - u.eye.xyz);
  let day = u.sun.w;
  let upp = v.away * 2.0 / (u.up.w * u.view.y) ;          // 一像素几格
  let pt = upp * u.view.w;                                 // 一个点几格
  let near = clamp(1.0 - upp * 12.0, 0.0, 1.0);
  var n = vec3f(m.xy * 2.0 - 1.0, 0.0);
  n.z = sqrt(max(1.0 - dot(n.xy, n.xy), 0.05));
  n = normalize(n);

  // 陆地：地表颜色加一点细纹
  let grain = fbm(v.p.xy * 9.0) * near + 0.5 * (1.0 - near);
  var base = c.rgb * (0.80 + 0.40 * grain);

  // 势力颜色
  let id = who(q);
  let paint = textureLoad(dye, vec2i(i32(id), 0), 0);
  let me = ids(id);
  let wet = smoothstep(0.35, 0.65, c.a);
  let tint = vec3f(paint.rgb) / 255.0;
  let deep = f32(paint.a) / 255.0;
  let luma = dot(base, vec3f(0.3, 0.55, 0.15));
  var wide = vec3f(0.0);
  if (id != 0u) {
    wide = around(q, id, me, 7.0 * pt * u.map.z);
    let k = clamp(deep * (mix(0.74, 0.50, near) + 1.1 * wide.x), 0.0, 0.9);
    let soft = mix(vec3f(dot(tint, vec3f(0.3, 0.55, 0.15))), tint, 0.78);
    base = mix(base, soft * (0.42 + 0.95 * luma), k * 0.82);
  } else {
    base = mix(vec3f(luma), base, 0.35) * 0.62;            // 省外压暗
  }

  let shade = mix(1.0, m.z, 0.62);
  let sun = max(dot(n, u.sun.xyz), 0.0) * shade;
  let cloud = mix(1.0, smoothstep(0.25, 0.62, fbm(v.p.xy * 0.022 + u.fwd.w * vec2f(0.010, 0.006))), 0.22);
  let day_light = vec3f(1.16, 1.07, 0.90) * sun * cloud + vec3f(0.36, 0.41, 0.48) * (0.6 + 0.4 * n.z);
  let moon = vec3f(0.10, 0.13, 0.22) * (0.5 + 0.9 * sun);
  var land = base * mix(moon, day_light, day);
  // 夜里城区亮灯
  let lamp = m.w * (0.45 + 0.55 * noise(v.p.xy * 5.0)) * (1.0 - day);
  land += vec3f(1.0, 0.72, 0.36) * lamp * 0.95;

  // 水面：近岸浅、远海深，有波纹和反光
  let t = u.fwd.w;
  let ripple = vec2f(noise(v.p.xy * 3.0 + t * vec2f(0.35, 0.2)) - noise(v.p.xy * 3.0 + vec2f(0.4, 0.0) + t * vec2f(0.35, 0.2)),
                     noise(v.p.yx * 3.4 - t * vec2f(0.25, 0.3)) - noise(v.p.yx * 3.4 + vec2f(0.4, 0.0) - t * vec2f(0.25, 0.3)));
  let wn = normalize(vec3f(ripple * 0.35 * near, 1.0));
  let open = smoothstep(0.55, 1.0, far_water);
  var water = mix(vec3f(0.20, 0.39, 0.44), vec3f(0.065, 0.19, 0.29), open);
  let fres = 0.03 + 0.55 * pow(1.0 - max(dot(-ray, wn), 0.0), 4.0);
  let gloss = pow(max(dot(reflect(ray, wn), u.sun.xyz), 0.0), 90.0);
  water = mix(water * mix(vec3f(0.10, 0.13, 0.20), vec3f(1.05), day), sky(reflect(ray, wn)), fres) + vec3f(1.0, 0.9, 0.7) * gloss * 0.35 * day;
  let foam = smoothstep(0.02, 0.4, c.a) * (1.0 - smoothstep(0.4, 0.98, c.a));
  water += vec3f(0.16) * foam * near * mix(0.25, 1.0, day);
  var o = mix(land, water, wet);

  // 三档边界：势力、内部军阀、县
  if (wide.z > 0.0) {
    let e1 = smoothstep(0.02, 0.30, around(q, id, me, 1.9 * pt * u.map.z).x);
    let b2 = around(q, id, me, 1.05 * pt * u.map.z);
    let b3 = around(q, id, me, 0.6 * pt * u.map.z);
    let ink = mix(0.55, 1.0, day);
    let dry = 1.0 - 0.45 * wet;
    o = mix(o, o * 0.45, smoothstep(0.02, 0.4, b3.z) * 0.55 * dry);
    o = mix(o, vec3f(0.97, 0.94, 0.84) * ink, smoothstep(0.02, 0.4, b2.y) * (1.0 - e1) * 0.80 * dry);
    o = mix(o, vec3f(0.055, 0.045, 0.05), e1 * (0.94 - 0.5 * wet));
  }

  // 拉近了画格子
  let grid = clamp((u.map.w - 12.0) / 10.0, 0.0, 1.0) * clamp(1.0 - upp * 22.0, 0.0, 1.0);
  if (grid > 0.0) {
    let row = v.p.y / 0.8660254; var best = 9.0; var next = 9.0;
    for (var j = -1; j <= 1; j++) {
      let r = floor(row) + f32(j); let odd = abs(r) % 2.0;
      let x0 = floor(v.p.x - 0.5 * odd);
      for (var i = -1; i <= 1; i++) {
        let d = distance(v.p.xy, vec2f(x0 + f32(i) + 0.5 + 0.5 * odd, (r + 0.5) * 0.8660254));
        if (d < best) { next = best; best = d; } else if (d < next) { next = d; }
      }
    }
    o = mix(o, o * 0.55, grid * (1.0 - smoothstep(0.0, 0.05 + upp * 1.5, next - best)) * 0.6);
  }

  // 远处罩上雾气；地图边缘也化进雾里
  let fog = 1.0 - exp(-pow(max(v.away / u.view.z - 0.9, 0.0) * 0.42, 1.6));
  let rim = min(min(v.p.x, v.p.y), min(u.map.x / u.map.z - v.p.x, u.map.y / u.map.z - v.p.y));
  let fade = 1.0 - smoothstep(0.0, 26.0, rim);
  o = mix(o, haze(), max(clamp(fog, 0.0, 0.92), fade));
  o = o / (1.0 + 0.16 * o) * 1.10;
  return vec4f(o + (hash(v.pos.xy) - 0.5) / 255.0, 1.0);
}

// 城里的房子：一个像素一栋，按远近淡出
struct House { @builtin(position) pos: vec4f, @location(0) c: vec3f, @location(1) away: f32, @location(2) lamp: f32 }
@vertex fn vs_house(@builtin(vertex_index) n: u32, @location(0) a: vec4f) -> House {
  // 五个面（没有底），每面两个三角
  let face = n / 6u; let k = n % 6u;
  let s = vec2f(f32(k == 1u || k == 3u || k == 4u), f32(k == 2u || k == 4u || k == 5u)) * 2.0 - 1.0;
  var v = vec3f(s, 1.0); var nn = vec3f(0.0, 0.0, 1.0);
  if (face == 1u) { v = vec3f(1.0, s.x, s.y); nn = vec3f(1.0, 0.0, 0.0); }
  if (face == 2u) { v = vec3f(-1.0, s.x, s.y); nn = vec3f(-1.0, 0.0, 0.0); }
  if (face == 3u) { v = vec3f(s.x, 1.0, s.y); nn = vec3f(0.0, 1.0, 0.0); }
  if (face == 4u) { v = vec3f(s.x, -1.0, s.y); nn = vec3f(0.0, -1.0, 0.0); }
  let r1 = hash(a.xy); let r2 = hash(a.yx + 3.1);
  let away0 = length(vec3f(a.xy, a.z) - u.eye.xyz);
  let grow = smoothstep(75.0, 45.0, away0);
  let half = vec3f(0.07 + 0.06 * r1, 0.07 + 0.06 * r2, 1.0);
  let p = vec3f(a.xy + v.xy * half.xy, a.z - 0.02 + (v.z * 0.5 + 0.5) * (a.w * grow + 0.0));
  let d = p - u.eye.xyz; let w = dot(d, u.fwd.xyz);
  var o: House;
  o.pos = vec4f(dot(d, u.right.xyz) * u.right.w, dot(d, u.up.xyz) * u.up.w, u.eye.w, w);
  if (grow <= 0.0) { o.pos = vec4f(0.0, 0.0, -1.0, 1.0); }
  let roof = mix(vec3f(0.44, 0.40, 0.38), vec3f(0.60, 0.38, 0.30), step(0.62, r2));
  let wall = mix(vec3f(0.80, 0.77, 0.70), vec3f(0.66, 0.62, 0.56), r1);
  let lit = max(dot(nn, u.sun.xyz), 0.0);
  let base = select(wall, roof, face == 0u);
  o.c = base * mix(vec3f(0.09, 0.11, 0.18), vec3f(1.05, 0.98, 0.84) * lit + vec3f(0.42, 0.46, 0.52), u.sun.w);
  o.lamp = f32(face != 0u) * step(0.45, r1) * (1.0 - u.sun.w);
  o.away = w;
  return o;
}
@fragment fn fs_house(v: House) -> @location(0) vec4f {
  var o = v.c + vec3f(1.0, 0.72, 0.36) * v.lamp * 0.8;
  let fog = 1.0 - exp(-pow(max(v.away / u.view.z - 0.9, 0.0) * 0.42, 1.6));
  o = mix(o, haze(), clamp(fog, 0.0, 0.92));
  return vec4f(o / (1.0 + 0.16 * o) * 1.10, 1.0);
}

struct Sky { @builtin(position) pos: vec4f, @location(0) xy: vec2f }
@vertex fn vs_sky(@builtin(vertex_index) n: u32) -> Sky {
  let p = vec2f(f32(n & 1u) * 4.0 - 1.0, f32(n >> 1u) * 4.0 - 1.0);
  return Sky(vec4f(p, 0.0, 1.0), p);
}
@fragment fn fs_sky(v: Sky) -> @location(0) vec4f {
  let ray = normalize(u.fwd.xyz + u.right.xyz * v.xy.x / u.right.w + u.up.xyz * v.xy.y / u.up.w);
  return vec4f(sky(ray) + (hash(v.pos.xy) - 0.5) / 255.0, 1.0);
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@fragment fn fs_copy(v: Sky) -> @location(0) vec4f {
  return vec4f(textureSample(picture, smp, vec2f(v.xy.x * 0.5 + 0.5, 0.5 - v.xy.y * 0.5)).rgb, 1.0);
}
