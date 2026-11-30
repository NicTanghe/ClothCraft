import package::contact::separated_beyond_envelope;

// Independent finite AVBD / squared-distance IPC-style barrier pipeline.
// All iteration decisions stay on the device. No global floating-point atomics.
public struct Term {ids:vec4u,info:vec4u,a:vec4f,b:vec4f,c:vec4f,gradients:array<vec4f,4>}
struct Particle {initial:vec4f, velocity_mass:vec4f,inertia_target:vec4f,delta:vec4f,energy:vec4f,cg:array<vec4f,7>}
struct Node {lo:vec4f,hi:vec4f,info:vec4u}
public struct Pair {ids:vec4u,kind:u32,slack:f32,dual:f32,rho:f32,next:vec4u,normal_curvature:vec4f,weights:vec4f,frozen:vec4f}
struct PairBuffer {count:atomic<u32>,pad0:u32,pad1:u32,pad2:u32,pairs:array<Pair>}
struct Control {error:atomic<u32>,alpha:atomic<u32>,accepted:atomic<u32>,sweep:u32,minimum:atomic<u32>,active_count:atomic<u32>,previous_count:u32,matched:atomic<u32>,primal:atomic<u32>,slack_residual:atomic<u32>,dual_change:atomic<u32>,force:atomic<u32>,trials:atomic<u32>,pad0:u32,pad1:u32,pad2:u32}
struct Config {
    counts:vec4u, // moving, all vertices, faces, edges
    sizes:vec4u, // terms, cooperative refit nodes, contact capacity, iterations
    roots:vec4u, // face moving/fixed, edge moving/fixed
    offsets:vec4u, // primitive records, BVH order, excluded CSR, material CSR
    extra:vec4u, // material indices, unused
    physical:vec4f, // dt, damping, barrier radius, barrier stiffness
    gravity:vec4f, // w: numerical clearance
    sphere:vec4f, // centre and radius; zero radius disables
    method:vec4u, // x: independent barrier AL experiment
    coupled:vec4u, // linear iterations, refit index offset, serial refit nodes, unused
}
@group(0) @binding(0) public var<storage,read_write> positions:array<vec4f>;
@group(0) @binding(1) public var<storage,read_write> particles:array<Particle>;
@group(0) @binding(2) public var<storage,read_write> terms:array<Term>;
@group(0) @binding(3) public var<storage,read> geometry:array<u32>;
@group(0) @binding(4) public var<storage,read_write> contacts:PairBuffer;
@group(0) @binding(5) public var<storage,read_write> heads:array<atomic<u32>>;
@group(0) @binding(6) var<storage,read_write> nodes:array<Node>;
@group(0) @binding(7) public var<storage,read_write> control:Control;
@group(0) @binding(8) public var<uniform> config:Config;
public fn at(v:u32,alpha:f32)->vec3f {
    if v>=config.counts.x || alpha==0 {return positions[v].xyz;}
    return positions[v].xyz+alpha*particles[v].delta.xyz;
}
public fn primitive(i:u32)->vec4u {
    let p=config.offsets.x+4u*i;
    return vec4u(geometry[p],geometry[p+1u],geometry[p+2u],geometry[p+3u]);
}
fn excluded(first: u32, end: u32, vertex: u32) -> bool {
    var lo = first;
    var hi = end;
    while lo < hi {
        let mid = lo + (hi - lo) / 2u;
        let other = geometry[mid];
        if other == vertex { return true; }
        if other < vertex { lo = mid + 1u; } else { hi = mid; }
    }
    return false;
}
fn adjacent(a: vec4u, b: vec4u) -> bool {
    // Short primitives repeat their last vertex in the unused xyz lanes.
    for (var i = 0u; i < a.w; i++) {
        if any(b.xyz == vec3u(a[i])) { return true; }
        let row = config.offsets.z + a[i];
        let first = geometry[row];
        let end = geometry[row + 1u];
        if first == end { continue; }
        for (var j = 0u; j < b.w; j++) {
            if excluded(first, end, b[j]) { return true; }
        }
    }
    return false;
}
struct Box {lo:vec3f,hi:vec3f}
fn bounds(p:vec4u)->Box {
    let a=positions[p.x].xyz;let b=positions[p.y].xyz;let c=positions[p.z].xyz;
    if p.w==3u {
        let n=cross(b-a,c-a);if !(dot(n,n)>1e-24) {atomicOr(&control.error,2u);}
    }
    return Box(min(a,min(b,c)),max(a,max(b,c)));
}
fn outside(a:Box,b:Box)->bool {
    let gap=max(max(a.lo-b.hi,b.lo-a.hi)-vec3f(config.gravity.w),vec3f(0));
    // Cover both primitives moving by the complete proposal envelope L.
    let radius=config.physical.z+2*proposal_radius()+4*config.gravity.w;
    return dot(gap,gap)>radius*radius;
}
var<workgroup> lower:array<vec3f,64>;
var<workgroup> upper:array<vec3f,64>;
@compute @workgroup_size(64)
fn refit(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32) {
    let index=geometry[config.coupled.y+group.x];
    let node=nodes[index];var lo=vec3f(1e30);var hi=vec3f(-1e30);
    for(var j=lane;j<node.info.y;j+=64u) {
        let b=bounds(primitive(geometry[config.offsets.y+node.info.x+j]));lo=min(lo,b.lo);hi=max(hi,b.hi);
    }
    lower[lane]=lo;upper[lane]=hi;workgroupBarrier();
    for(var stride=32u;stride>0u;stride/=2u) {
        if lane<stride {lower[lane]=min(lower[lane],lower[lane+stride]);upper[lane]=max(upper[lane],upper[lane+stride]);}
        workgroupBarrier();
    }
    if lane==0u {nodes[index].lo=vec4f(lower[0],0);nodes[index].hi=vec4f(upper[0],0);}
}
// A lane can refit a small node without a workgroup reduction. Like refit,
// this reads the current primitives, so nodes can run in any order.
@compute @workgroup_size(64)
fn refit_small(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= config.coupled.z { return; }
    let index = geometry[config.coupled.y + config.sizes.y + id.x];
    let node = nodes[index];
    var lo = vec3f(1e30);
    var hi = vec3f(-1e30);
    for (var j = 0u; j < node.info.y; j++) {
        let b = bounds(primitive(geometry[config.offsets.y + node.info.x + j]));
        lo = min(lo, b.lo);
        hi = max(hi, b.hi);
    }
    nodes[index].lo = vec4f(lo, 0);
    nodes[index].hi = vec4f(hi, 0);
}
@compute @workgroup_size(64)
fn search(@builtin(global_invocation_id) id:vec3u) {
    if atomicLoad(&control.error)!=0u {return;}
    let query=id.x;if query>=config.counts.y+config.counts.w {return;}
    let edge=query>=config.counts.y;
    var ai=query;var roots=config.roots.xy;
    if edge {ai=query+config.counts.z;roots=config.roots.zw;}
    let av=primitive(ai);let moving=any(av.xyz<vec3u(config.counts.x));let query_box=bounds(av);
    for(var root_index=0u;root_index<2u;root_index++) {
        let root_index_value=roots[root_index];if root_index_value==0xffffffffu {continue;}
        let end=nodes[root_index_value].info.z;var index=root_index_value;
        loop {
            if index>=end {break;}
            let node=nodes[index];
            if (!moving && (node.info.w&2u)==0u) || outside(query_box,Box(node.lo.xyz,node.hi.xyz)) {index=node.info.z;continue;}
            if (node.info.w&1u)==0u {index++;continue;}
            index=node.info.z;
            for(var j=0u;j<node.info.y;j++) {
                let bi=geometry[config.offsets.y+node.info.x+j];if edge && ai>=bi {continue;}
                let bv=primitive(bi);if outside(query_box,bounds(bv)) || adjacent(av,bv) {continue;}
                var pair:Pair;
                if edge {pair.ids=vec4u(av.xy,bv.xy);pair.kind=1u;}
                else {pair.ids=vec4u(av.x,bv.xyz);pair.kind=0u;}
                if separated_beyond_envelope(pair) {continue;}
                let slot=atomicAdd(&contacts.count,1u);
                if slot>=config.sizes.z {atomicOr(&control.error,1u);continue;}
                contacts.pairs[slot].ids=pair.ids;contacts.pairs[slot].kind=pair.kind;
            }
        }
    }
}
@compute @workgroup_size(64)
fn clear_heads(@builtin(global_invocation_id) id:vec3u) {
    if id.x<config.counts.x {atomicStore(&heads[id.x],0xffffffffu);}
}
// Integer atomic insertion creates conflict-free contact incidence. Each vertex
// gathers in floating point; no fixed-point force overflow or lost float adds.
@compute @workgroup_size(64)
fn link(@builtin(global_invocation_id) id:vec3u) {
    let slot=id.x;if slot>=min(atomicLoad(&contacts.count),config.sizes.z) {return;}
    for(var j=0u;j<4u;j++) {
        let v=contacts.pairs[slot].ids[j];
        if v<config.counts.x {contacts.pairs[slot].next[j]=atomicExchange(&heads[v],slot);}
    }
}
@compute @workgroup_size(64)
fn predict(@builtin(global_invocation_id) id:vec3u) {
    let v=id.x;if v>=config.counts.x {return;}
    let p=positions[v];particles[v].initial=p;particles[v].delta=vec4f(0);
    let dt=config.physical.x;let damp=1+dt*config.physical.y;
    let inertia_target=p.xyz+(particles[v].velocity_mass.xyz*dt+config.gravity.xyz*dt*dt)/damp;
    particles[v].inertia_target=vec4f(inertia_target,particles[v].velocity_mass.w*damp/(dt*dt));
}
@compute @workgroup_size(64)
fn reset_stiffness(@builtin(global_invocation_id) id:vec3u) {
    if id.x<config.sizes.x {terms[id.x].c.w=select(0.1,1.0,config.sizes.w<=2u);}
}
@compute @workgroup_size(1)
fn begin_sweep() {
    atomicStore(&control.primal,0u);atomicStore(&control.slack_residual,0u);atomicStore(&control.dual_change,0u);
    atomicStore(&control.minimum,bitcast<u32>(1e30));atomicStore(&control.active_count,0u);
    atomicStore(&contacts.count,0u);atomicStore(&control.alpha,bitcast<u32>(1.0));atomicStore(&control.accepted,0u);
}

public fn proposal_radius()->f32 {return bitcast<f32>(config.method.w)*config.physical.z;}
