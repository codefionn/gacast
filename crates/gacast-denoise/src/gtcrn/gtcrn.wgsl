// One GTCRN streaming step, as compute kernels. The CPU model in gtcrn.rs is the oracle.
//
// Three storage buffers, all flat f32:
//   w  weights, packed by gpu.rs (read only)
//   a  activations, one region per tensor (the spectrum goes in and comes out here)
//   s  recurrent state (depthwise histories, GRU hidden states), kept between hops
// Each dispatch has its own small uniform of u32 parameters, filled by gpu.rs. A GRU is
// packed as wih [3h][in], whh [3h][h], bih [3h], bhh [3h] back to back, so one offset
// names all four.

@group(0) @binding(0) var<storage, read> w: array<f32>;
@group(0) @binding(1) var<storage, read_write> a: array<f32>;
@group(0) @binding(2) var<storage, read_write> s: array<f32>;
@group(0) @binding(3) var<uniform> pv: array<vec4<u32>, 16>;

fn p(i: u32) -> u32 {
    return pv[i / 4u][i % 4u];
}

fn sigmoid(x: f32) -> f32 {
    return 1.0 / (1.0 + exp(-clamp(x, -30.0, 30.0)));
}

fn tanh_(x: f32) -> f32 {
    return tanh(clamp(x, -15.0, 15.0));
}

fn prelu(x: f32, off: u32, n: u32, c: u32) -> f32 {
    if x >= 0.0 {
        return x;
    }
    var k = 0u;
    if n > 1u {
        k = c;
    }
    return x * w[off + k];
}

// ---- features: magnitude, real, imaginary; high bins through the ERB filter bank ----
fn chan(spec: u32, c: u32, k: u32) -> f32 {
    let re = a[spec + 2u * k];
    let im = a[spec + 2u * k + 1u];
    if c == 0u {
        return sqrt(re * re + im * im + 1e-12);
    }
    if c == 1u {
        return re;
    }
    return im;
}

// p: 0 spec, 1 dst [3][129], 2 erb_fc [64][192]
@compute @workgroup_size(64)
fn features(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if idx >= 387u {
        return;
    }
    let c = idx / 129u;
    let f = idx % 129u;
    var v = 0.0;
    if f < 65u {
        v = chan(p(0u), c, f);
    } else {
        let o = f - 65u;
        for (var j = 0u; j < 192u; j++) {
            v += w[p(2u) + o * 192u + j] * chan(p(0u), c, 65u + j);
        }
    }
    a[p(1u) + idx] = v;
}

// ---- each bin with its two neighbours ----
// p: 0 src [C][F], 1 dst [C][3][F], 2 C, 3 F
@compute @workgroup_size(64)
fn unfold3(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let cc = p(2u);
    let ff = p(3u);
    if idx >= cc * 3u * ff {
        return;
    }
    let c = idx / (3u * ff);
    let r = idx % (3u * ff);
    let k = r / ff;
    let f = r % ff;
    let fi = i32(f) + i32(k) - 1;
    var v = 0.0;
    if fi >= 0 && fi < i32(ff) {
        v = a[p(0u) + c * ff + u32(fi)];
    }
    a[p(1u) + idx] = v;
}

// ---- 1x5 convolution over frequency, stride 2, plain or transposed, then BN and activation ----
// p: 0 src, 1 dst, 2 cin, 3 cout, 4 groups, 5 fin, 6 fout, 7 transposed, 8 weights,
//    9 bn scale, 10 bn shift, 11 act (0 prelu, 1 tanh), 12 slopes, 13 slope count
@compute @workgroup_size(64)
fn freqconv(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let cout = p(3u);
    let fin = p(5u);
    let fout = p(6u);
    if idx >= cout * fout {
        return;
    }
    let oc = idx / fout;
    let fo = idx % fout;
    let cin_g = p(2u) / p(4u);
    let cout_g = cout / p(4u);
    let g = oc / cout_g;
    var sum = 0.0;
    if p(7u) == 0u {
        for (var ic = 0u; ic < cin_g; ic++) {
            for (var k = 0u; k < 5u; k++) {
                let fi = i32(fo * 2u + k) - 2;
                if fi >= 0 && fi < i32(fin) {
                    sum += w[p(8u) + (oc * cin_g + ic) * 5u + k]
                        * a[p(0u) + (g * cin_g + ic) * fin + u32(fi)];
                }
            }
        }
    } else {
        let o = oc - g * cout_g;
        for (var il = 0u; il < cin_g; il++) {
            let ic = g * cin_g + il;
            for (var k = 0u; k < 5u; k++) {
                let t = i32(fo) + 2 - i32(k);
                if t >= 0 && t % 2 == 0 && t / 2 < i32(fin) {
                    sum += w[p(8u) + (ic * cout_g + o) * 5u + k] * a[p(0u) + ic * fin + u32(t / 2)];
                }
            }
        }
    }
    sum = sum * w[p(9u) + oc] + w[p(10u) + oc];
    if p(11u) == 0u {
        sum = prelu(sum, p(12u), p(13u), oc);
    } else {
        sum = tanh_(sum);
    }
    a[p(1u) + idx] = sum;
}

// ---- 1x1 convolution, BN, optional PReLU ----
// p: 0 src [in][f], 1 dst [out][f], 2 in, 3 out, 4 f, 5 weights [out][in], 6 scale, 7 shift,
//    8 slopes, 9 slope count (0 = no activation)
@compute @workgroup_size(64)
fn pointwise(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let nin = p(2u);
    let ff = p(4u);
    if idx >= p(3u) * ff {
        return;
    }
    let o = idx / ff;
    let k = idx % ff;
    var sum = 0.0;
    for (var i = 0u; i < nin; i++) {
        sum += w[p(5u) + o * nin + i] * a[p(0u) + i * ff + k];
    }
    sum = sum * w[p(6u) + o] + w[p(7u) + o];
    if p(9u) > 0u {
        sum = prelu(sum, p(8u), p(9u), o);
    }
    a[p(1u) + idx] = sum;
}

// ---- causal depthwise 3x3 convolution with a history of earlier frames ----
// One workgroup per channel. The history is s[hist + slot * 528 + c * 33 + f], oldest first.
// p: 0 h [16][33], 1 dst, 2 hist, 3 dilation, 4 weights [16][3][3], 5 scale, 6 shift,
//    7 slopes, 8 slope count
@compute @workgroup_size(64)
fn gt_depthwise(@builtin(local_invocation_id) lid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
    let c = wid.x;
    let f = lid.x;
    let dil = p(3u);
    let frame = 528u;
    var d = 0.0;
    if f < 33u {
        for (var kt = 0u; kt < 3u; kt++) {
            for (var kf = 0u; kf < 3u; kf++) {
                let fi = i32(f) + i32(kf) - 1;
                if fi >= 0 && fi < 33 {
                    var v = 0.0;
                    if kt < 2u {
                        v = s[p(2u) + kt * dil * frame + c * 33u + u32(fi)];
                    } else {
                        v = a[p(0u) + c * 33u + u32(fi)];
                    }
                    d += w[p(4u) + (c * 3u + kt) * 3u + kf] * v;
                }
            }
        }
        d = d * w[p(5u) + c] + w[p(6u) + c];
        d = prelu(d, p(7u), p(8u), c);
        a[p(1u) + c * 33u + f] = d;
    }
    storageBarrier();
    workgroupBarrier();
    if f < 33u {
        let n = 2u * dil;
        for (var slot = 0u; slot + 1u < n; slot++) {
            s[p(2u) + slot * frame + c * 33u + f] = s[p(2u) + (slot + 1u) * frame + c * 33u + f];
        }
        s[p(2u) + (n - 1u) * frame + c * 33u + f] = a[p(0u) + c * 33u + f];
    }
}

// ---- GRU ----
var<workgroup> gx: array<f32, 528>;
var<workgroup> gh: array<f32, 528>;
var<workgroup> ya: array<f32, 528>;
var<workgroup> fa: array<f32, 528>;
var<workgroup> red: array<f32, 256>;

// New hidden value `i` of a GRU at weight offset `g`, input gx[xb..], state gh[hb..].
fn gru_unit(g: u32, nin: u32, nh: u32, i: u32, xb: u32, hb: u32) -> f32 {
    let wih = g;
    let whh = wih + 3u * nh * nin;
    let bih = whh + 3u * nh * nh;
    let bhh = bih + 3u * nh;
    var gi: array<f32, 3>;
    var gg: array<f32, 3>;
    for (var q = 0u; q < 3u; q++) {
        var si = w[bih + q * nh + i];
        for (var j = 0u; j < nin; j++) {
            si += w[wih + (q * nh + i) * nin + j] * gx[xb + j];
        }
        var sh = w[bhh + q * nh + i];
        for (var j = 0u; j < nh; j++) {
            sh += w[whh + (q * nh + i) * nh + j] * gh[hb + j];
        }
        gi[q] = si;
        gg[q] = sh;
    }
    let r = sigmoid(gi[0] + gg[0]);
    let z = sigmoid(gi[1] + gg[1]);
    let n = tanh_(gi[2] + r * gg[2]);
    return (1.0 - z) * n + z * gh[hb + i];
}

// ---- temporal recurrent attention, then the channel shuffle ----
// One workgroup. p: 0 h [8][33], 1 x2 [8][33], 2 dst [16][33], 3 state [16], 4 gru (8 -> 16),
//    5 fc (weights [8][16] then bias [8])
@compute @workgroup_size(64)
fn tra(@builtin(local_invocation_id) lid: vec3<u32>) {
    let t = lid.x;
    if t < 8u {
        var acc = 0.0;
        for (var f = 0u; f < 33u; f++) {
            let v = a[p(0u) + t * 33u + f];
            acc += v * v;
        }
        gx[t] = acc / 33.0;
    }
    if t < 16u {
        gh[t] = s[p(3u) + t];
    }
    workgroupBarrier();
    var hn = 0.0;
    if t < 16u {
        hn = gru_unit(p(4u), 8u, 16u, t, 0u, 0u);
    }
    workgroupBarrier();
    if t < 16u {
        gh[t] = hn;
        s[p(3u) + t] = hn;
    }
    workgroupBarrier();
    if t < 8u {
        var v = w[p(5u) + 128u + t];
        for (var j = 0u; j < 16u; j++) {
            v += w[p(5u) + t * 16u + j] * gh[j];
        }
        ya[t] = sigmoid(v);
    }
    workgroupBarrier();
    for (var idx = t; idx < 264u; idx += 64u) {
        let c = idx / 33u;
        a[p(2u) + 2u * c * 33u + idx % 33u] = a[p(0u) + idx] * ya[c];
        a[p(2u) + (2u * c + 1u) * 33u + idx % 33u] = a[p(1u) + idx];
    }
}

fn reduce_sum(t: u32, v: f32) -> f32 {
    red[t] = v;
    workgroupBarrier();
    for (var st = 128u; st > 0u; st >>= 1u) {
        if t < st {
            red[t] += red[t + st];
        }
        workgroupBarrier();
    }
    let r = red[0];
    workgroupBarrier();
    return r;
}

// ---- grouped dual path RNN over 16 channels x 33 frequency positions ----
// One workgroup of 256. p: 0 src [16][33], 1 dst [16][33], 2 state [33][16],
//   3..6 intra GRUs (rnn1 fw, rnn1 bw, rnn2 fw, rnn2 bw; 8 -> 4), 7 intra fc, 8 intra layer
//   norm (weight [528] then bias [528]), 9..10 inter GRUs (8 -> 8), 11 inter fc, 12 inter norm
@compute @workgroup_size(256)
fn dpgrnn(@builtin(local_invocation_id) lid: vec3<u32>) {
    let t = lid.x;
    // Intra: bidirectional GRU over frequency, one per half of the channels.
    let ch = t / 4u;
    let u = t % 4u;
    let half_ = ch / 2u;
    let dir = ch % 2u;
    for (var st = 0u; st < 33u; st++) {
        var f = st;
        if dir == 1u {
            f = 32u - st;
        }
        if t < 16u {
            gx[ch * 8u + u] = a[p(0u) + (half_ * 8u + u) * 33u + f];
            gx[ch * 8u + u + 4u] = a[p(0u) + (half_ * 8u + u + 4u) * 33u + f];
        }
        workgroupBarrier();
        var hn = 0.0;
        if t < 16u {
            hn = gru_unit(p(3u + ch), 8u, 4u, u, ch * 8u, ch * 4u);
        }
        workgroupBarrier();
        if t < 16u {
            gh[ch * 4u + u] = hn;
            ya[f * 16u + half_ * 8u + dir * 4u + u] = hn;
        }
    }
    workgroupBarrier();
    // Intra fully connected layer, layer norm over everything, residual.
    for (var idx = t; idx < 528u; idx += 256u) {
        let f = idx / 16u;
        let o = idx % 16u;
        var v = w[p(7u) + 256u + o];
        for (var i = 0u; i < 16u; i++) {
            v += w[p(7u) + o * 16u + i] * ya[f * 16u + i];
        }
        fa[idx] = v;
    }
    workgroupBarrier();
    var part = 0.0;
    for (var idx = t; idx < 528u; idx += 256u) {
        part += fa[idx];
    }
    let mean = reduce_sum(t, part) / 528.0;
    part = 0.0;
    for (var idx = t; idx < 528u; idx += 256u) {
        part += (fa[idx] - mean) * (fa[idx] - mean);
    }
    let inv = 1.0 / sqrt(reduce_sum(t, part) / 528.0 + 1e-8);
    for (var idx = t; idx < 528u; idx += 256u) {
        let f = idx / 16u;
        let c = idx % 16u;
        gx[idx] = a[p(0u) + c * 33u + f]
            + (fa[idx] - mean) * inv * w[p(8u) + idx] + w[p(8u) + 528u + idx];
        gh[idx] = s[p(2u) + idx];
    }
    workgroupBarrier();
    // Inter: one GRU per frequency position and half, stepping in time.
    for (var idx = t; idx < 528u; idx += 256u) {
        let f = idx / 16u;
        let hf = (idx / 8u) % 2u;
        let uu = idx % 8u;
        let base = f * 16u + hf * 8u;
        fa[idx] = gru_unit(p(9u + hf), 8u, 8u, uu, base, base);
    }
    workgroupBarrier();
    for (var idx = t; idx < 528u; idx += 256u) {
        s[p(2u) + idx] = fa[idx];
        let f = idx / 16u;
        let o = idx % 16u;
        var v = w[p(11u) + 256u + o];
        for (var i = 0u; i < 16u; i++) {
            v += w[p(11u) + o * 16u + i] * fa[f * 16u + i];
        }
        ya[idx] = v;
    }
    workgroupBarrier();
    part = 0.0;
    for (var idx = t; idx < 528u; idx += 256u) {
        part += ya[idx];
    }
    let mean2 = reduce_sum(t, part) / 528.0;
    part = 0.0;
    for (var idx = t; idx < 528u; idx += 256u) {
        part += (ya[idx] - mean2) * (ya[idx] - mean2);
    }
    let inv2 = 1.0 / sqrt(reduce_sum(t, part) / 528.0 + 1e-8);
    for (var idx = t; idx < 528u; idx += 256u) {
        let f = idx / 16u;
        let c = idx % 16u;
        a[p(1u) + c * 33u + f] = gx[idx]
            + (ya[idx] - mean2) * inv2 * w[p(12u) + idx] + w[p(12u) + 528u + idx];
    }
}

// p: 0 x, 1 y, 2 dst, 3 n
@compute @workgroup_size(64)
fn add(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < p(3u) {
        a[p(2u) + gid.x] = a[p(0u) + gid.x] + a[p(1u) + gid.x];
    }
}

// ---- back from the ERB bands to 257 bins, then the complex ratio mask ----
// p: 0 spec, 1 mask [2][129], 2 ierb_fc [192][64], 3 dst
@compute @workgroup_size(64)
fn mask(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    if k >= 257u {
        return;
    }
    var m0 = 0.0;
    var m1 = 0.0;
    if k < 65u {
        m0 = a[p(1u) + k];
        m1 = a[p(1u) + 129u + k];
    } else {
        for (var j = 0u; j < 64u; j++) {
            let wt = w[p(2u) + (k - 65u) * 64u + j];
            m0 += wt * a[p(1u) + 65u + j];
            m1 += wt * a[p(1u) + 129u + 65u + j];
        }
    }
    let re = a[p(0u) + 2u * k];
    let im = a[p(0u) + 2u * k + 1u];
    a[p(3u) + 2u * k] = re * m0 - im * m1;
    a[p(3u) + 2u * k + 1u] = im * m0 + re * m1;
}
