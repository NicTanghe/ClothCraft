// Both resident fitting solvers evaluate the same motion threshold.
// Express a velocity change as displacement over the current timestep.
public fn unstable_motion(
    before: vec3f,
    after: vec3f,
    dt: f32,
    damping: f32,
    gravity: vec3f,
    radius: f32,
) -> bool {
    let previous_step = before * dt;
    let current_step = after * dt;
    let free = (previous_step + gravity * (dt * dt)) / (1.0 + damping * dt);
    let delta = current_step - free;
    let kick = dot(delta, delta);
    let radius_squared = radius * radius;
    return !(kick <= 3.402823e38)
        || kick >= 16.0 * radius_squared
        || (kick >= radius_squared
            && dot(previous_step, current_step) < 0.0
            && min(dot(previous_step, previous_step), dot(current_step, current_step)) >= 0.0625 * radius_squared);
}
