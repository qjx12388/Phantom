/// Critically-damped spring interpolator that settles cleanly to allow `ControlFlow::Wait`.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    pub omega: f32,
}

impl Spring {
    pub fn new(initial: f32, omega: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
            omega,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn step(&mut self, dt_secs: f32) -> bool {
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let dt = dt_secs.clamp(0.0005, 0.05);
        // Critically-damped spring: x'' = -omega^2 (x - target) - 2*omega*x'
        let x = self.value - self.target;
        let exp = (-self.omega * dt).exp();
        let temp = (self.velocity + self.omega * x) * dt;
        self.velocity = (self.velocity - self.omega * temp) * exp;
        self.value = self.target + (x + temp) * exp;

        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }

    #[inline]
    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < 0.05 && self.velocity.abs() < 0.5
    }
}
