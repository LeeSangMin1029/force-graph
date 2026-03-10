use std::f32::consts::PI;

use glam::{Mat4, Vec3, Vec4};

const PHI_MIN: f32 = 0.001;
const PHI_MAX: f32 = PI - 0.001;
const DISTANCE_MIN: f32 = 1.0;
const DISTANCE_MAX: f32 = 10_000.0;
const DEFAULT_FOV_DEG: f32 = 60.0;
const DEFAULT_NEAR: f32 = 0.1;
const DEFAULT_FAR: f32 = 50_000.0;
const DEFAULT_AUTO_ROTATE_SPEED: f32 = 0.3;

/// Orbit camera for 3D force-directed graph viewing.
///
/// Uses spherical coordinates (`theta`, `phi`, `distance`) around a `target`
/// point to compute the eye position.
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    pub theta: f32,
    pub phi: f32,
    pub aspect: f32,
    pub fov: f32,
    pub near: f32,
    pub far: f32,
    pub auto_rotate: bool,
    pub auto_rotate_speed: f32,
}

impl OrbitCamera {
    /// Create a new orbit camera with distance automatically derived from graph bounds.
    ///
    /// `graph_bounds` is the approximate radius of the graph bounding sphere.
    /// The camera is placed far enough away to see the entire graph.
    #[must_use]
    pub fn new(graph_bounds: f32) -> Self {
        let distance = (graph_bounds * 2.5).clamp(DISTANCE_MIN, DISTANCE_MAX);
        Self {
            target: Vec3::ZERO,
            distance,
            theta: 0.0,
            phi: PI / 3.0,
            aspect: 16.0 / 9.0,
            fov: DEFAULT_FOV_DEG.to_radians(),
            near: DEFAULT_NEAR,
            far: DEFAULT_FAR,
            auto_rotate: true,
            auto_rotate_speed: DEFAULT_AUTO_ROTATE_SPEED,
        }
    }

    /// Compute the eye position from spherical coordinates.
    ///
    /// `eye = target + distance * (sin(phi)*cos(theta), cos(phi), sin(phi)*sin(theta))`
    #[must_use]
    pub fn eye_position(&self) -> Vec3 {
        let (sin_phi, cos_phi) = self.phi.sin_cos();
        let (sin_theta, cos_theta) = self.theta.sin_cos();
        self.target
            + self.distance
                * Vec3::new(sin_phi * cos_theta, cos_phi, sin_phi * sin_theta)
    }

    /// Build the view matrix using right-handed look-at.
    #[must_use]
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye_position(), self.target, Vec3::Y)
    }

    /// Build the perspective projection matrix (right-handed, depth 0..1).
    #[must_use]
    pub fn projection_matrix(&self) -> Mat4 {
        Mat4::perspective_rh(self.fov, self.aspect, self.near, self.far)
    }

    /// Combined view-projection matrix (`projection * view`).
    #[must_use]
    pub fn view_projection(&self) -> Mat4 {
        self.projection_matrix() * self.view_matrix()
    }

    /// Rotate the camera by a mouse drag delta (in radians-like units).
    ///
    /// `dx` rotates horizontally (theta), `dy` rotates vertically (phi).
    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.theta += dx;
        self.phi = (self.phi - dy).clamp(PHI_MIN, PHI_MAX);
    }

    /// Zoom the camera by adjusting distance. Positive `delta` zooms in.
    pub fn zoom(&mut self, delta: f32) {
        self.distance = (self.distance - delta).clamp(DISTANCE_MIN, DISTANCE_MAX);
    }

    /// Pan the camera target in the view plane.
    ///
    /// `dx` and `dy` are screen-space deltas scaled by the caller.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let view = self.view_matrix();
        // Extract right and up vectors from the view matrix columns transposed.
        let right = Vec3::new(view.col(0).x, view.col(1).x, view.col(2).x).normalize();
        let up = Vec3::new(view.col(0).y, view.col(1).y, view.col(2).y).normalize();

        let pan_speed = self.distance * 0.002;
        self.target += right * (-dx * pan_speed) + up * (dy * pan_speed);
    }

    /// Advance auto-rotation by `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        if self.auto_rotate {
            self.theta += self.auto_rotate_speed * dt;
        }
    }

    /// Update the aspect ratio after a window resize.
    pub fn resize(&mut self, width: u32, height: u32) {
        if height > 0 {
            #[expect(clippy::cast_precision_loss, reason = "window dimensions fit in f32")]
            let aspect = width as f32 / height as f32;
            self.aspect = aspect;
        }
    }

    /// Unproject a screen-space coordinate into a ray in world space.
    ///
    /// Returns `(origin, direction)` where origin is the eye position and
    /// direction is a normalised vector pointing into the scene.
    #[must_use]
    pub fn screen_to_ray(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> (Vec3, Vec3) {
        // Convert screen coords to NDC [-1, 1].
        let ndc_x = (2.0 * x) / width - 1.0;
        let ndc_y = 1.0 - (2.0 * y) / height;

        let inv_vp = self.view_projection().inverse();

        let near_point = inv_vp * Vec4::new(ndc_x, ndc_y, 0.0, 1.0);
        let far_point = inv_vp * Vec4::new(ndc_x, ndc_y, 1.0, 1.0);

        let near_world = near_point.truncate() / near_point.w;
        let far_world = far_point.truncate() / far_point.w;

        let origin = self.eye_position();
        let direction = (far_world - near_world).normalize();

        (origin, direction)
    }
}
