//! 3D 地形：真实高程的网格，显卡画，按卫星地表上色，县的颜色和边界在着色器里贴上去。
//!
//! 先画到自己的贴图上（要深度、要抗锯齿），再整张贴回 egui。坐标：x = 列，y = 行 × ROW（往南为正），z 往上，单位都是一格（500 米）。

use super::*;
use project571_rs::region;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use std::io::Read;

/// 山抬高几倍：照真实比例看，全省几乎是平的。
const LIFT: f32 = 3.0;
const FOV: f32 = 38.0;
const NEAR: f32 = 0.5;
/// 一块地形每边几个格子（外面再包一圈裙边挡缝）。
const PATCH: usize = 64;
/// 染色表一行多长：县的编号 + 1，留够 `Faction::MOST` 个县。
pub const DYES: usize = 4096;
const MIPS: u32 = 7;

pub struct Relief {
    pub w: usize,
    pub h: usize,
    /// 一格战场几个像素。
    pub k: f32,
    /// 海拔（米）、地表类别、县号 + 1。
    z: Vec<i16>,
    cover: Vec<u8>,
    county: Vec<u16>,
    /// 32 像素一格的平均海拔：镜头跟着它起伏，不颠簸。
    calm: (usize, Vec<f32>),
}

impl Relief {
    /// 一张图的细地形；没有文件就没有 3D。
    pub fn of(map: &Nation) -> Option<Relief> {
        if map.spec.ends_with(".map") { Relief::load(&map.spec.replace(".map", ".relief")) } else { Relief::join(map) }
    }

    /// 按行做差、高低字节分开存的海拔。
    fn heights(d: &[u8], w: usize, n: usize) -> Vec<i16> {
        let mut z = vec![0i16; n];
        for (r, row) in z.chunks_mut(w).enumerate() {
            let mut v = 0i16;
            for (c, x) in row.iter_mut().enumerate() {
                let i = r * w + c;
                v = v.wrapping_add(i16::from_le_bytes([d[i], d[n + i]]));
                *x = v;
            }
        }
        z
    }

    /// 拼出来的图：把各地区的细地形贴到一起。太大就隔几个像素取一个，显卡的贴图边长有上限。
    fn join(map: &Nation) -> Option<Relief> {
        const K: i32 = 3;
        let (c, r) = (map.terrain.cols, map.terrain.rows);
        let down = |row: i32| (row as f32 * ROW * K as f32).round() as i32;
        let (x0, y0) = (map.corner.0 * K, down(map.corner.1));
        let (fw, fh) = (c * K, down(r));
        let skip = (fw.max(fh) + 8191) / 8192;
        let (w, h) = ((fw / skip) as usize, (fh / skip) as usize);
        let (mut z, mut cover, mut county) = (vec![0i16; w * h], vec![0u8; w * h], vec![0u16; w * h]);
        let mut first = 0u16;
        for a in region::choose(&map.spec).ok()? {
            let ([dx, dy, pw, ph], d) = region::open(&a.id, "relief", b"RGF1").ok()?;
            let (pw, n) = (pw as usize, pw as usize * ph as usize);
            if d.len() != 5 * n {
                return None;
            }
            let p = Relief::heights(&d, pw, n);
            for y in 0..h {
                let sy = y as i32 * skip + y0 - dy;
                if !(0..ph).contains(&sy) {
                    continue;
                }
                for x in 0..w {
                    let sx = x as i32 * skip + x0 - dx;
                    if !(0..pw as i32).contains(&sx) {
                        continue;
                    }
                    let (i, to) = (sy as usize * pw + sx as usize, y * w + x);
                    let who = u16::from_le_bytes([d[3 * n + i], d[4 * n + i]]);
                    // 自己的地说了算，边上那一圈只填空白
                    if who > 0 || cover[to] == 0 && d[2 * n + i] > 0 {
                        (z[to], cover[to]) = (p[i], d[2 * n + i]);
                        county[to] = if who > 0 { who + first } else { 0 };
                    }
                }
            }
            first += a.counties as u16;
        }
        Some(Relief::made(w, h, K as f32 / skip as f32, z, cover, county))
    }

    /// 读 scripts/nation/relief.py 做的文件。
    pub fn load(path: &str) -> Option<Relief> {
        let exe = std::env::current_exe().unwrap_or_default();
        let near = exe.ancestors().skip(1).take(3).map(|d| d.join(path));
        let p = std::iter::once(std::path::PathBuf::from(path)).chain(near).find(|p| p.exists())?;
        let mut b = Vec::new();
        flate2::read::GzDecoder::new(std::fs::File::open(p).ok()?).take(1 << 28).read_to_end(&mut b).ok()?;
        let int = |i: usize| b.get(i * 4..i * 4 + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()) as usize);
        let (w, h, k) = (int(0)?, int(1)?, int(2)?);
        let n = w.checked_mul(h)?;
        if w > 8192 || h > 8192 || k == 0 || b.len() != 12 + 4 * n {
            return None;
        }
        let d = &b[12..];
        Some(Relief::made(w, h, k as f32, Relief::heights(d, w, n), d[2 * n..3 * n].to_vec(), d[3 * n..].iter().map(|&x| x as u16).collect()))
    }

    fn made(w: usize, h: usize, k: f32, z: Vec<i16>, cover: Vec<u8>, county: Vec<u16>) -> Relief {
        let cw = w.div_ceil(32);
        let calm = (0..cw * h.div_ceil(32)).map(|i| {
            let (mut sum, mut m) = (0.0, 0.0);
            for y in (i / cw * 32..(i / cw * 32 + 32).min(h)).step_by(4) {
                for x in (i % cw * 32..(i % cw * 32 + 32).min(w)).step_by(4) {
                    (sum, m) = (sum + z[y * w + x].max(0) as f32, m + 1.0);
                }
            }
            sum / m
        }).collect();
        Relief { w, h, k, z, cover, county, calm: (cw, calm) }
    }

    fn mix(w: usize, h: usize, x: f32, y: f32, at: impl Fn(usize) -> f32) -> f32 {
        let (x, y) = (x.clamp(0.0, w as f32 - 1.001), y.clamp(0.0, h as f32 - 1.001));
        let (i, j, u, v) = (x as usize, y as usize, x.fract(), y.fract());
        let (i2, j2) = ((i + 1).min(w - 1), (j + 1).min(h - 1));
        let row = |j: usize| at(j * w + i) * (1.0 - u) + at(j * w + i2) * u;
        row(j) * (1.0 - v) + row(j2) * v
    }

    /// 地面有多高（格）。
    pub fn alt(&self, x: f32, y: f32) -> f32 {
        Self::mix(self.w, self.h, x * self.k - 0.5, y * self.k - 0.5, |i| self.z[i].max(0) as f32) * LIFT / 500.0
    }

    fn calm(&self, x: f32, y: f32) -> f32 {
        let (w, v) = (&self.calm.0, &self.calm.1);
        Self::mix(*w, v.len() / w, x * self.k / 32.0 - 0.5, y * self.k / 32.0 - 0.5, |i| v[i]) * LIFT / 500.0
    }
}

type V3 = [f32; 3];
fn add(a: V3, b: V3, k: f32) -> V3 {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// 镜头。`at`、`zoom` 和平面图共用：盯着哪、那里一格几像素。
#[derive(Clone, Copy)]
pub struct Lens {
    eye: V3,
    f: V3,
    r: V3,
    u: V3,
    focal: f32,
    dist: f32,
    zoom: f32,
    rect: Rect,
}

impl Lens {
    /// `yaw` 0 = 从南往北看；`pitch` = 离地平线多高，都是弧度。
    pub fn new(land: &Relief, rect: Rect, at: Vec2, zoom: f32, yaw: f32, pitch: f32) -> Lens {
        let focal = rect.height() * 0.5 / (FOV.to_radians() * 0.5).tan();
        let dist = focal / zoom;
        let ((sy, cy), (sp, cp)) = (yaw.sin_cos(), pitch.sin_cos());
        let back = [sy * cp, cy * cp, sp];
        let mut eye = add([at.x, at.y, land.calm(at.x, at.y)], back, dist);
        // 别钻进山里
        eye[2] = eye[2].max(land.alt(eye[0], eye[1]) + 2.5);
        let f = back.map(|x| -x);
        let r = [cy, -sy, 0.0];
        let u = [f[1] * r[2] - f[2] * r[1], f[2] * r[0] - f[0] * r[2], f[0] * r[1] - f[1] * r[0]];
        Lens { eye, f, r, u, focal, dist, zoom, rect }
    }

    /// 世界 → 屏幕；在镜头后面的放到老远。
    pub fn see(&self, p: V3) -> Pos2 {
        let v = add(p, self.eye, -1.0);
        let d = dot(v, self.f);
        if d < NEAR {
            return Pos2::new(-1e6, -1e6);
        }
        let k = self.focal / d;
        self.rect.center() + Vec2::new(dot(v, self.r) * k, -dot(v, self.u) * k)
    }

    /// 那里的东西该画多大（盯着的地方 = 1）。
    pub fn scale(&self, p: V3) -> f32 {
        self.dist / dot(add(p, self.eye, -1.0), self.f).max(NEAR)
    }

    /// 屏幕 → 地面上哪（x、y）。看着天就给远处的一点。
    pub fn pick(&self, land: &Relief, m: Pos2) -> Vec2 {
        let (x, y) = ((m.x - self.rect.center().x) / self.focal, (self.rect.center().y - m.y) / self.focal);
        let d = add(add(self.f, self.r, x), self.u, y);
        let at = |t: f32| add(self.eye, d, t);
        let under = |t: f32| { let p = at(t); p[2] <= land.alt(p[0], p[1]) };
        let (mut t, far) = (0.0, if d[2] < -0.02 { (-self.eye[2] / d[2]).min(self.dist * 6.0) } else { self.dist * 6.0 });
        let step = far / 256.0;
        while t < far && !under(t + step) {
            t += step;
        }
        let (mut a, mut b) = (t, t + step);
        for _ in 0..12 {
            let c = (a + b) / 2.0;
            if under(c) { b = c } else { a = c }
        }
        let p = at(a);
        Vec2::new(p[0], p[1])
    }

    /// 屏幕 → 盯着的那个高度的水平面上哪；拖动平移用，不会因为山头跳。
    pub fn slide(&self, m: Pos2, z: f32) -> Option<Vec2> {
        let (x, y) = ((m.x - self.rect.center().x) / self.focal, (self.rect.center().y - m.y) / self.focal);
        let d = add(add(self.f, self.r, x), self.u, y);
        let t = (z - self.eye[2]) / d[2];
        (d[2] < -0.05 && t > 0.0).then(|| { let p = add(self.eye, d, t); Vec2::new(p[0], p[1]) })
    }
}

/// 一帧要的东西。
pub struct Scene {
    pub land: Arc<Relief>,
    pub lens: Lens,
    /// 各县（编号 + 1）：[红、绿、蓝、多浓]、[势力、军阀]（各两个字节），都是 `DYES` 个；0 = 省外和海。
    pub dye: Arc<Vec<[u8; 4]>>,
    /// 秒；白天 1、黑夜 0。
    pub time: f32,
    pub day: f32,
    /// 一个点几个像素。
    pub ppp: f32,
    pub format: wgpu::TextureFormat,
}

struct Gpu {
    terrain: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    copy: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    patches: wgpu::Buffer,
    bind: wgpu::BindGroup,
    dye: wgpu::Texture,
    last: Arc<Vec<[u8; 4]>>,
    copy_layout: wgpu::BindGroupLayout,
    target: Option<Target>,
    count: u32,
    /// 每块地形的最高点，挑看得见的块时用。
    tall: Vec<f32>,
    /// 房子，按地形块排好；每块从第几栋到第几栋；这一帧画哪几段。
    house: wgpu::RenderPipeline,
    houses: wgpu::Buffer,
    rows: Vec<(u32, u32)>,
    shown: Vec<(u32, u32)>,
}

struct Target {
    size: [u32; 2],
    multi: wgpu::TextureView,
    depth: wgpu::TextureView,
    flat: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const MOST: usize = 4096;

/// 缩一半，每四个像素取平均。
fn halve<T: Copy, const N: usize>(w: usize, h: usize, v: &[[T; N]], f: impl Fn([T; 4]) -> T + Sync) -> (usize, usize, Vec<[T; N]>) {
    let (a, b) = ((w / 2).max(1), (h / 2).max(1));
    let out = (0..a * b).map(|i| {
        let (x, y) = (i % a * 2, i / a * 2);
        let (x2, y2) = ((x + 1).min(w - 1), (y + 1).min(h - 1));
        let q = [v[y * w + x], v[y * w + x2], v[y2 * w + x], v[y2 * w + x2]];
        std::array::from_fn(|k| f([q[0][k], q[1][k], q[2][k], q[3][k]]))
    }).collect();
    (a, b, out)
}

fn bytes<T: Copy, const N: usize>(v: &[[T; N]]) -> &[u8] {
    // 只用在 u8、u16、f32、u32 的数组上，没有空隙
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}

fn upload<T: Copy, const N: usize>(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, w: usize, h: usize, v: Vec<[T; N]>, mips: u32, f: impl Fn([T; 4]) -> T + Sync) -> wgpu::Texture {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("relief"),
        size: wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (mut w, mut h, mut v) = (w, h, v);
    for level in 0..mips {
        if level > 0 {
            (w, h, v) = halve(w, h, &v, &f);
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            bytes(&v),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some((w * std::mem::size_of::<[T; N]>()) as u32), rows_per_image: Some(h as u32) },
            wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        );
    }
    tex
}

fn noise(x: usize, y: usize) -> f32 {
    let n = (x as u32).wrapping_mul(374_761_393).wrapping_add((y as u32).wrapping_mul(668_265_263));
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 1023) as f32 / 1023.0
}

/// 地表上色：[红、绿、蓝、是不是水]，和 [法线 x、法线 y、晒不晒得到太阳、城里的灯]。
fn paint(r: &Relief) -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
    let (w, h) = (r.w, r.h);
    let z = |x: usize, y: usize| r.z[y * w + x].max(0) as f32;
    // 太阳在西北：沿对角线一路扫过去，低于前面山头影子的就晒不到
    let mut dark = vec![0f32; w * h];
    let fall = 500.0 / r.k * std::f32::consts::SQRT_2 * 0.62 / LIFT;
    for y in 0..h {
        for x in 0..w {
            let here = z(x, y);
            dark[y * w + x] = if x == 0 || y == 0 { here } else { here.max(dark[(y - 1) * w + x - 1] - fall) };
        }
    }
    let (mut color, mut form) = (vec![[0u8; 4]; w * h], vec![[0u8; 4]; w * h]);
    let rows = h.div_ceil(8);
    std::thread::scope(|s| {
        for (n, (a, b)) in color.chunks_mut(rows * w).zip(form.chunks_mut(rows * w)).enumerate() {
            let (dark, z) = (&dark, &z);
            s.spawn(move || {
                for (i, (a, b)) in a.iter_mut().zip(b).enumerate() {
                    let (x, y) = (i % w, n * rows + i / w);
                    let (e, q, big) = (z(x, y), noise(x, y), noise(x / 3 + 77, y / 3));
                    let mix = |p: V3, q: V3, t: f32| add(p, add(q, p, -1.0), t.clamp(0.0, 1.0));
                    let c: V3 = match r.cover[y * w + x] {
                        1 => mix(mix([72.0, 104.0, 58.0], [52.0, 84.0, 54.0], e / 700.0), [96.0, 110.0, 74.0], (e - 900.0) / 700.0),
                        2 | 3 => [128.0, 140.0, 84.0],
                        4 => mix([150.0, 158.0, 92.0], [184.0, 172.0, 108.0], big),
                        5 => mix([176.0, 164.0, 152.0], [206.0, 192.0, 176.0], q),
                        8 => [46.0, 84.0, 104.0],
                        _ => [158.0, 142.0, 112.0],
                    };
                    let c = c.map(|v| (v * (0.9 + 0.2 * q)).clamp(0.0, 255.0) as u8);
                    let wet = r.cover[y * w + x] == 8;
                    *a = [c[0], c[1], c[2], if wet { 255 } else { 0 }];
                    let (x0, x1, y0, y1) = (x.saturating_sub(1), (x + 1).min(w - 1), y.saturating_sub(1), (y + 1).min(h - 1));
                    let g = LIFT * r.k / 1000.0;
                    let (dx, dy) = ((z(x1, y) - z(x0, y)) * g, (z(x, y1) - z(x, y0)) * g);
                    let l = (dx * dx + dy * dy + 1.0).sqrt();
                    let lit = (1.0 - (dark[y * w + x] - e) / 40.0).clamp(0.0, 1.0);
                    let town = if r.cover[y * w + x] == 5 && q > 0.35 { 255 } else { 0 };
                    *b = [((-dx / l * 0.5 + 0.5) * 255.0) as u8, ((-dy / l * 0.5 + 0.5) * 255.0) as u8, (lit * 255.0) as u8, town];
                }
            });
        }
    });
    (color, form)
}

impl Gpu {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, s: &Scene) -> Gpu {
        use wgpu::*;
        let r = &*s.land;
        let (color, form) = paint(r);
        let avg = |q: [u8; 4]| ((q.iter().map(|&x| x as u32).sum::<u32>() + 2) / 4) as u8;
        let color = upload(device, queue, TextureFormat::Rgba8Unorm, r.w, r.h, color, MIPS, avg);
        let form = upload(device, queue, TextureFormat::Rgba8Unorm, r.w, r.h, form, MIPS, avg);
        let tall = upload(device, queue, TextureFormat::R32Float, r.w, r.h, r.z.iter().map(|&z| [z.max(0) as f32 * LIFT / 500.0]).collect(), MIPS, |q: [f32; 4]| q.iter().sum::<f32>() / 4.0);
        let county = upload(device, queue, TextureFormat::R16Uint, r.w, r.h, r.county.iter().map(|&c| [c]).collect(), 1, |q: [u16; 4]| q[0]);
        let dye = upload(device, queue, TextureFormat::Rgba8Uint, DYES, 2, s.dye.to_vec(), 1, |q: [u8; 4]| q[0]);
        let buffer = |size: usize, usage| device.create_buffer(&BufferDescriptor { label: Some("relief"), size: size as u64, usage: usage | BufferUsages::COPY_DST, mapped_at_creation: false });
        let uniform = buffer(8 * 16, BufferUsages::UNIFORM);
        let patches = buffer(MOST * 16, BufferUsages::VERTEX);
        let both = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let tex = |n: u32, sample_type| BindGroupLayoutEntry { binding: n, visibility: both, ty: BindingType::Texture { multisampled: false, sample_type, view_dimension: TextureViewDimension::D2 }, count: None };
        let smooth = TextureSampleType::Float { filterable: true };
        let sampler = BindGroupLayoutEntry { binding: 6, visibility: ShaderStages::FRAGMENT, ty: BindingType::Sampler(SamplerBindingType::Filtering), count: None };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("relief"),
            entries: &[
                BindGroupLayoutEntry { binding: 0, visibility: both, ty: BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                tex(1, TextureSampleType::Float { filterable: false }), tex(2, smooth), tex(3, smooth), tex(4, TextureSampleType::Uint), tex(5, TextureSampleType::Uint), sampler,
            ],
        });
        let copy_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("relief copy"), entries: &[BindGroupLayoutEntry { binding: 0, ..tex(0, smooth) }, sampler] });
        let fine = device.create_sampler(&SamplerDescriptor { mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, mipmap_filter: MipmapFilterMode::Linear, anisotropy_clamp: 8, ..Default::default() });
        let view = |t: &Texture| t.create_view(&Default::default());
        let views = [view(&tall), view(&color), view(&form), view(&county), view(&dye)];
        let mut entries = vec![BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }, BindGroupEntry { binding: 6, resource: BindingResource::Sampler(&fine) }];
        entries.extend(views.iter().enumerate().map(|(i, v)| BindGroupEntry { binding: 1 + i as u32, resource: BindingResource::TextureView(v) }));
        let bind = device.create_bind_group(&BindGroupDescriptor { label: Some("relief"), layout: &layout, entries: &entries });
        let module = device.create_shader_module(ShaderModuleDescriptor { label: Some("relief"), source: ShaderSource::Wgsl(include_str!("relief.wgsl").into()) });
        let pipe = |vs: &str, fs: &str, layout: &BindGroupLayout, buffers: &[Option<VertexBufferLayout>], depth: Option<(bool, CompareFunction)>| {
            let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor { label: Some("relief"), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("relief"),
                layout: Some(&layout),
                vertex: VertexState { module: &module, entry_point: Some(vs), buffers, compilation_options: Default::default() },
                primitive: Default::default(),
                depth_stencil: depth.map(|(write, compare)| DepthStencilState { format: DEPTH, depth_write_enabled: Some(write), depth_compare: Some(compare), stencil: Default::default(), bias: Default::default() }),
                multisample: MultisampleState { count: if depth.is_some() { SAMPLES } else { 1 }, ..Default::default() },
                fragment: Some(FragmentState { module: &module, entry_point: Some(fs), targets: &[Some(ColorTargetState { format: s.format, blend: None, write_mask: ColorWrites::ALL })], compilation_options: Default::default() }),
                multiview_mask: None,
                cache: None,
            })
        };
        let patch = VertexBufferLayout { array_stride: 16, step_mode: VertexStepMode::Instance, attributes: &vertex_attr_array![0 => Float32x4] };
        let (pw, ph) = (r.w.div_ceil(PATCH), r.h.div_ceil(PATCH));
        let most = (0..pw * ph).map(|i| {
            let (x, y) = (i % pw * PATCH, i / pw * PATCH);
            (y..(y + PATCH).min(r.h)).flat_map(|y| r.z[y * r.w + x..y * r.w + (x + PATCH).min(r.w)].iter()).copied().max().unwrap_or(0).max(0) as f32 * LIFT / 500.0
        }).collect();
        // 城区每个像素一栋，随机空出三成
        let (mut list, mut rows): (Vec<[f32; 4]>, Vec<(u32, u32)>) = (Vec::new(), Vec::new());
        for i in 0..pw * ph {
            let from = list.len() as u32;
            for y in i / pw * PATCH..(i / pw * PATCH + PATCH).min(r.h) {
                for x in i % pw * PATCH..(i % pw * PATCH + PATCH).min(r.w) {
                    let (a, b) = (noise(x + 31, y), noise(x, y + 57));
                    if r.cover[y * r.w + x] == 5 && a > 0.3 {
                        let (px, py) = ((x as f32 + 0.3 + 0.4 * b) / r.k, (y as f32 + 0.3 + 0.4 * a) / r.k);
                        // 四周都是城的地方楼高一点
                        let crowd = [(0i32, 3i32), (0, -3), (3, 0), (-3, 0)].iter().filter(|d| {
                            let (u, v) = ((x as i32 + d.0).clamp(0, r.w as i32 - 1), (y as i32 + d.1).clamp(0, r.h as i32 - 1));
                            r.cover[v as usize * r.w + u as usize] == 5
                        }).count() as f32;
                        list.push([px, py, r.alt(px, py), 0.05 + 0.03 * crowd * b * b + 0.05 * a]);
                    }
                }
            }
            rows.push((from, list.len() as u32));
        }
        let houses = buffer(list.len().max(1) * 16, BufferUsages::VERTEX);
        queue.write_buffer(&houses, 0, bytes(&list));
        Gpu {
            house: pipe("vs_house", "fs_house", &layout, &[Some(patch.clone())], Some((true, CompareFunction::Greater))),
            houses,
            rows,
            shown: Vec::new(),
            terrain: pipe("vs_land", "fs_land", &layout, &[Some(patch)], Some((true, CompareFunction::Greater))),
            sky: pipe("vs_sky", "fs_sky", &layout, &[], Some((false, CompareFunction::Always))),
            copy: pipe("vs_sky", "fs_copy", &copy_layout, &[], None),
            uniform,
            patches,
            bind,
            dye,
            last: s.dye.clone(),
            copy_layout,
            target: None,
            count: 0,
            tall: most,
        }
    }

    fn resize(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat, size: [u32; 2]) {
        use wgpu::*;
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let make = |format, sample_count, usage| {
            let t = device.create_texture(&TextureDescriptor { label: Some("relief target"), size: Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 }, mip_level_count: 1, sample_count, dimension: TextureDimension::D2, format, usage: TextureUsages::RENDER_ATTACHMENT | usage, view_formats: &[] });
            t.create_view(&Default::default())
        };
        let flat = make(format, 1, TextureUsages::TEXTURE_BINDING);
        let sampler = device.create_sampler(&Default::default());
        let bind = device.create_bind_group(&BindGroupDescriptor { label: Some("relief copy"), layout: &self.copy_layout, entries: &[BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&flat) }, BindGroupEntry { binding: 6, resource: BindingResource::Sampler(&sampler) }] });
        self.target = Some(Target { size, multi: make(format, SAMPLES, TextureUsages::empty()), depth: make(DEPTH, SAMPLES, TextureUsages::empty()), flat, bind });
    }

    /// 挑出看得见的地形块，远的用粗网格。返回 [左、上、步长、第几级]（像素）。
    fn pick(&self, s: &Scene) -> Vec<[f32; 4]> {
        let (r, l) = (&s.land, &s.lens);
        let mut out = Vec::new();
        let big = PATCH << (MIPS - 1);
        let mut todo: Vec<(usize, usize, u32)> = (0..r.h.div_ceil(big)).flat_map(|y| (0..r.w.div_ceil(big)).map(move |x| (x * big, y * big, MIPS - 1))).collect();
        let half = l.rect.size() / 2.0 / l.focal;
        let (sx, sy) = ((1.0 + half.x * half.x).sqrt(), (1.0 + half.y * half.y).sqrt());
        while let Some((x, y, lod)) = todo.pop() {
            if x >= r.w || y >= r.h {
                continue;
            }
            let side = PATCH << lod;
            let top = {
                let n = 1usize << lod;
                let pw = r.w.div_ceil(PATCH);
                (0..n * n).filter_map(|i| { let (a, b) = (x / PATCH + i % n, y / PATCH + i / n); (a < pw).then(|| self.tall.get(b * pw + a)).flatten() }).fold(0f32, |a, &b| a.max(b))
            };
            let k = side as f32 / r.k;
            let mid = [x as f32 / r.k + k / 2.0, y as f32 / r.k + k / 2.0, top / 2.0];
            let ball = (k * k / 2.0 + top * top / 4.0).sqrt();
            let v = add(mid, l.eye, -1.0);
            let (d, a, b) = (dot(v, l.f), dot(v, l.r).abs(), dot(v, l.u).abs());
            if d < -ball || a - d * half.x > ball * sx || b - d * half.y > ball * sy {
                continue;
            }
            // 一小格在屏幕上超过两个多像素就再细分
            let near = (dot(v, v).sqrt() - ball).max(NEAR);
            let px = l.focal * s.ppp * (1 << lod) as f32 / r.k / near;
            if lod > 0 && px > 2.6 {
                let h = side / 2;
                todo.extend([(x, y, lod - 1), (x + h, y, lod - 1), (x, y + h, lod - 1), (x + h, y + h, lod - 1)]);
            } else if out.len() < MOST {
                out.push([x as f32, y as f32, (1 << lod) as f32, lod as f32]);
            }
        }
        out
    }
}

impl CallbackTrait for Scene {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, _: &ScreenDescriptor, encoder: &mut wgpu::CommandEncoder, all: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        if !all.contains::<Gpu>() {
            all.insert(Gpu::new(device, queue, self));
        }
        let g: &mut Gpu = all.get_mut().unwrap();
        let px = |v: f32| ((v * self.ppp).round() as u32).clamp(1, 8192);
        let l = &self.lens;
        let size = [px(l.rect.width()), px(l.rect.height())];
        g.resize(device, self.format, size);
        if !Arc::ptr_eq(&g.last, &self.dye) {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &g.dye, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                bytes(&self.dye),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(DYES as u32 * 4), rows_per_image: Some(2) },
                wgpu::Extent3d { width: DYES as u32, height: 2, depth_or_array_layers: 1 },
            );
            g.last = self.dye.clone();
        }
        let list = g.pick(self);
        g.count = list.len() as u32;
        // 近处的块才画房子
        let (pw, r, eye) = (self.land.w.div_ceil(PATCH), &self.land, l.eye);
        g.shown = list.iter().filter(|p| p[3] <= 1.0).flat_map(|p| {
            let n = 1usize << p[3] as u32;
            (0..n * n).map(move |i| (p[0] as usize / PATCH + i % n, p[1] as usize / PATCH + i / n))
        }).filter(|&(x, y)| {
            let (cx, cy) = (((x * PATCH + PATCH / 2) as f32) / r.k - eye[0], ((y * PATCH + PATCH / 2) as f32) / r.k - eye[1]);
            x < pw && cx.hypot(cy).hypot(eye[2]) < 75.0 + 16.0
        }).filter_map(|(x, y)| g.rows.get(y * pw + x).copied()).filter(|x| x.0 < x.1).collect();
        queue.write_buffer(&g.patches, 0, bytes(&list));
        let fy = l.focal * 2.0 / l.rect.height();
        let w4 = |v: V3, x: f32| [v[0], v[1], v[2], x];
        let u = [
            w4(l.eye, NEAR), w4(l.r, l.focal * 2.0 / l.rect.width()), w4(l.u, fy), w4(l.f, self.time),
            [-0.52, -0.52, 0.68, self.day],
            [self.land.w as f32, self.land.h as f32, self.land.k, l.zoom],
            [size[0] as f32, size[1] as f32, l.dist, self.ppp],
            [0.0; 4],
        ];
        queue.write_buffer(&g.uniform, 0, bytes(&u));
        let t = g.target.as_ref().unwrap();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("relief"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &t.multi, resolve_target: Some(&t.flat), depth_slice: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Discard } })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &t.depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &g.bind, &[]);
        pass.set_pipeline(&g.sky);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(&g.terrain);
        pass.set_vertex_buffer(0, g.patches.slice(..));
        pass.draw(0..((PATCH + 2) * (PATCH + 2) * 6) as u32, 0..g.count);
        pass.set_pipeline(&g.house);
        pass.set_vertex_buffer(0, g.houses.slice(..));
        for &(a, b) in &g.shown {
            pass.draw(0..30, a..b);
        }
        drop(pass);
        Vec::new()
    }

    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, all: &CallbackResources) {
        if let Some((g, t)) = all.get::<Gpu>().and_then(|g| Some((g, g.target.as_ref()?))) {
            pass.set_pipeline(&g.copy);
            pass.set_bind_group(0, &t.bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

pub fn draw(ui: &egui::Ui, rect: Rect, s: Scene) {
    ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, s));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 鼠标点哪就是哪：地面 → 屏幕 → 地面，转着看、斜着看都对得上；山后面看不见的不算。
    #[test]
    fn click_lands_where_it_points() {
        let land = Relief::load("data/zhejiang.relief").expect("细地形");
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let (mut good, mut all) = (0, 0);
        for (yaw, pitch, zoom) in [(0.0, 0.9, 1.5), (0.7, 0.6, 8.0), (-1.2, 1.2, 30.0), (3.0, 0.4, 14.0)] {
            let l = Lens::new(&land, rect, Vec2::new(400.0, 300.0), zoom, yaw, pitch);
            for i in 0..100 {
                let m = Pos2::new(100.0 + 150.0 * (i % 10) as f32, 420.0 + 45.0 * (i / 10) as f32);
                let g = l.pick(&land, m);
                all += 1;
                good += (l.see([g.x, g.y, land.alt(g.x, g.y)]).distance(m) < 3.0) as usize;
            }
        }
        assert!(good * 100 >= all * 97, "{good} / {all}");
    }
}
