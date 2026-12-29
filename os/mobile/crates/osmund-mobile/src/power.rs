#![forbid(unsafe_code)]
//! Zero-bloat power, RAM, 10–120Hz LTPO VRR, deep-sleep, and 0 MB idle local-AI budget model.

use crate::device::{DeviceProfile, DisplaySpec};

/// Runtime snapshot of mobile resource usage.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerTelemetry {
    pub osmund_idle_ram_mb: u64,
    pub ai_idle_ram_mb: u64,
    pub ai_model_loaded: bool,
    pub ai_idle_secs: u64,
    pub skin_temp_c: u32,
    pub overnight_drain_pct_per_hour: f64,
    pub avg_frame_ms: f64,
    pub screen_on_hours_per_day: f64,
}

impl PowerTelemetry {
    pub fn compliant_for(device: &DeviceProfile) -> Self {
        Self {
            osmund_idle_ram_mb: device.budgets.osmund_idle_ram_mb.saturating_sub(40),
            ai_idle_ram_mb: 0,
            ai_model_loaded: false,
            ai_idle_secs: 0,
            skin_temp_c: 31,
            overnight_drain_pct_per_hour: (device.budgets.overnight_drain_pct_per_hour * 0.85)
                .max(0.35),
            avg_frame_ms: device.budgets.target_frame_budget_ms * 0.65,
            screen_on_hours_per_day: 4.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PowerBudgetReport {
    pub ram_within_budget: bool,
    pub ai_zero_idle_compliant: bool,
    pub frame_budget_compliant: bool,
    pub deep_sleep_compliant: bool,
    pub thermal_compliant: bool,
    pub estimated_mixed_battery_hours: f64,
}

impl PowerBudgetReport {
    pub fn all_pass(&self) -> bool {
        self.ram_within_budget
            && self.ai_zero_idle_compliant
            && self.frame_budget_compliant
            && self.deep_sleep_compliant
            && self.thermal_compliant
    }
}

/// Evaluates observed resource telemetry against any phone's declared budgets.
pub fn evaluate_power_budget(
    device: &DeviceProfile,
    telemetry: &PowerTelemetry,
) -> PowerBudgetReport {
    let ram_within_budget = telemetry.osmund_idle_ram_mb <= device.budgets.osmund_idle_ram_mb;
    let ai_zero_idle_compliant = if telemetry.ai_model_loaded && telemetry.ai_idle_secs >= 60 {
        false
    } else if !telemetry.ai_model_loaded {
        telemetry.ai_idle_ram_mb == 0
    } else {
        telemetry.ai_idle_ram_mb <= device.budgets.ai_active_peak_ram_mb
    };
    let frame_budget_compliant = telemetry.avg_frame_ms <= device.budgets.target_frame_budget_ms;
    let deep_sleep_compliant =
        telemetry.overnight_drain_pct_per_hour <= device.budgets.overnight_drain_pct_per_hour;
    let thermal_compliant = telemetry.skin_temp_c <= device.budgets.max_skin_temp_c;
    let estimated_mixed_battery_hours = estimate_mixed_battery_hours(device, telemetry);

    PowerBudgetReport {
        ram_within_budget,
        ai_zero_idle_compliant,
        frame_budget_compliant,
        deep_sleep_compliant,
        thermal_compliant,
        estimated_mixed_battery_hours,
    }
}

/// Estimates mixed daily battery endurance (hours) for any smartphone based on battery capacity,
/// OLED dark-theme savings, LTPO VRR efficiency, and deep-sleep drain.
pub fn estimate_mixed_battery_hours(device: &DeviceProfile, telemetry: &PowerTelemetry) -> f64 {
    let capacity_wh = (f64::from(device.battery_mah) * 3.85) / 1000.0;
    let sleep_power_w = (telemetry.overnight_drain_pct_per_hour / 100.0) * capacity_wh;

    // Active screen+SoC power draw scales with panel tech (OLED + LTPO Admiralty Dark saves ~22%).
    let base_active_w = if device.display.oled && device.display.vrr_ltpo {
        1.55
    } else if device.display.oled {
        1.78
    } else {
        2.10
    };
    let active_fraction = (telemetry.screen_on_hours_per_day / 24.0).clamp(0.05, 0.50);
    let avg_power_w = active_fraction * base_active_w + (1.0 - active_fraction) * sleep_power_w;
    if avg_power_w <= 0.05 {
        return 72.0;
    }
    ((capacity_wh / avg_power_w) * 10.0).round() / 10.0
}

/// Mirrors `shell/GesturePhysics.js::selectRefreshRateHz` in Rust for deterministic zero-`dyn` policy checks.
#[inline]
pub fn select_ltpo_refresh_hz(
    display: &DisplaySpec,
    screen_off: bool,
    touch_active: bool,
    fling_velocity_dp_s: u32,
    video_fps: Option<u32>,
) -> u32 {
    if screen_off {
        return 0;
    }
    let min_hz = display.min_refresh_hz.max(1);
    let max_hz = display.max_refresh_hz.max(min_hz);

    if touch_active || fling_velocity_dp_s >= 120 {
        return max_hz;
    }
    if let Some(fps) = video_fps.filter(|&v| v > 0) {
        if fps <= 30 && min_hz <= 30 && display.vrr_ltpo {
            return 30;
        }
        if fps <= 60 && max_hz >= 60 {
            return 60;
        }
        return fps.clamp(min_hz, max_hz);
    }
    if display.vrr_ltpo {
        min_hz
    } else {
        max_hz.min(60)
    }
}
