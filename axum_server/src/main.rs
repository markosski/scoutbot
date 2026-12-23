// src/main.rs
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::{get, post},
    Router,
};
use std::{
    fs,
    net::SocketAddr,
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    net::UdpSocket,
    sync::{Mutex, Notify},
    task::spawn,
    time::sleep,
};

const UDP_TARGET_ADDR: &str = "127.0.0.1:12345";
const IMPULSE_INTERVAL_MS: u64 = 50;
const MOVE_LEASE_TIMEOUT_MS: u64 = 750;

const MIN_SPEED_PCT: u8 = 50;
const MAX_SPEED_PCT: u8 = 100;
const DEFAULT_SPEED_PCT: u8 = 100;

// Easy-start ramp: first 5 impulses (5 * 50 ms = 250 ms) ramp from MIN_PWM up to target PWM.
const RAMP_STEPS: u32 = 5;
const MIN_PWM: u8 = 128; // 50% PWM — matches MIN_SPEED_PCT on the slider

#[derive(Debug, Clone)]
struct ActiveMove {
    direction: char,
    ramp_step: u32,
    expires_at: Instant,
}

// Shared state to track the current movement lease and speed settings
struct AppState {
    active_move: Mutex<Option<ActiveMove>>,
    notify: Notify,
    speed_pct: AtomicU8,
    ramp_enabled: AtomicBool,
}

impl AppState {
    fn new() -> Self {
        Self {
            active_move: Mutex::new(None),
            notify: Notify::new(),
            speed_pct: AtomicU8::new(DEFAULT_SPEED_PCT),
            ramp_enabled: AtomicBool::new(true),
        }
    }
}

/// Starts a new movement or renews an existing same-direction lease in place without resetting ramp.
/// Returns `true` if a new movement (or direction change) started and the drive loop should wake immediately.
fn apply_move_command(
    active: &mut Option<ActiveMove>,
    direction: char,
    now: Instant,
    lease_duration: Duration,
) -> bool {
    let new_expiry = now + lease_duration;
    if let Some(current) = active.as_mut() {
        if current.direction == direction {
            current.expires_at = new_expiry;
            return false;
        }
    }

    *active = Some(ActiveMove {
        direction,
        ramp_step: 0,
        expires_at: new_expiry,
    });
    true
}

/// Evaluates the next 50 ms drive tick.
/// Returns `Some((direction, pwm))` if the lease is active, or `None` if idle or expired (clearing expired leases).
fn next_drive_impulse(
    active: &mut Option<ActiveMove>,
    now: Instant,
    speed_pct: u8,
    ramp_enabled: bool,
) -> Option<(char, u8)> {
    let current = active.as_mut()?;
    if now >= current.expires_at {
        *active = None;
        return None;
    }

    let target_pwm = speed_pct_to_pwm(speed_pct);
    current.ramp_step = (current.ramp_step + 1).min(RAMP_STEPS);
    let pwm = compute_ramp_pwm(target_pwm, current.ramp_step, ramp_enabled);
    Some((current.direction, pwm))
}

fn clamp_speed_pct(pct: u8) -> u8 {
    pct.clamp(MIN_SPEED_PCT, MAX_SPEED_PCT)
}

fn speed_pct_to_pwm(pct: u8) -> u8 {
    let clamped = clamp_speed_pct(pct) as u32;
    ((clamped * 255 + 50) / 100) as u8
}

fn compute_ramp_pwm(target_pwm: u8, step: u32, ramp_enabled: bool) -> u8 {
    if !ramp_enabled || target_pwm <= MIN_PWM || RAMP_STEPS <= 1 {
        return target_pwm;
    }
    let clamped_step = step.clamp(1, RAMP_STEPS);
    let span = (target_pwm - MIN_PWM) as u32;
    MIN_PWM + ((span * (clamped_step - 1)) / (RAMP_STEPS - 1)) as u8
}

async fn send_udp_packet(payload: &[u8]) {
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0").await {
        if let Ok(target_addr) = UDP_TARGET_ADDR.parse::<SocketAddr>() {
            let _ = socket.send_to(payload, &target_addr).await;
        }
    }
}

async fn drive_loop(state: Arc<AppState>) {
    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .expect("failed to bind drive UDP socket");
    let target_addr = UDP_TARGET_ADDR
        .parse::<SocketAddr>()
        .expect("invalid UDP_TARGET_ADDR");
    let mut was_moving = false;

    loop {
        let impulse = {
            let mut active = state.active_move.lock().await;
            let was_active = active.is_some();
            let speed_pct = state.speed_pct.load(Ordering::Relaxed);
            let ramp_enabled = state.ramp_enabled.load(Ordering::Relaxed);
            let next = next_drive_impulse(&mut active, Instant::now(), speed_pct, ramp_enabled);
            if was_active && next.is_none() {
                println!("Move lease expired; stopping.");
            }
            next
        };

        match impulse {
            Some((direction, pwm)) => {
                let payload = format!("{direction}{pwm}\n");
                let _ = socket.send_to(payload.as_bytes(), &target_addr).await;
                was_moving = true;

                tokio::select! {
                    _ = sleep(Duration::from_millis(IMPULSE_INTERVAL_MS)) => {}
                    _ = state.notify.notified() => {}
                }
            }
            None => {
                if was_moving {
                    let _ = socket.send_to(b"s0\n", &target_addr).await;
                    was_moving = false;
                }
                state.notify.notified().await;
            }
        }
    }
}

#[tokio::main]
async fn main() {
    // Initialize shared state
    let state = Arc::new(AppState::new());

    // Start the single permanent drive loop
    spawn(drive_loop(Arc::clone(&state)));

    // Build the application with routes
    let app = Router::new()
        .route("/", get(home))
        .route("/move/:direction", post(move_direction))
        .route("/stop", post(stop_current_task))
        .route("/speed", get(get_speed))
        .route("/speed/:percent", post(set_speed))
        .route("/ramp", get(get_ramp))
        .route("/ramp/:enabled", post(set_ramp))
        .route("/shutdown", post(shutdown_pi))
        .layer(Extension(state));

    // Define the address for the server to bind to
    let addr = SocketAddr::from(([0, 0, 0, 0], 3000));

    // Run the server
    println!("Server running at http://{}", addr);
    axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .await
        .unwrap();
}

async fn home() -> impl IntoResponse {
    let html_content = fs::read_to_string("index.html").unwrap_or_else(|_| {
        "<p>Error reading file, make sure file is in the root dir of the application</p>"
            .to_string()
    });

    Html(html_content)
}

async fn get_speed(Extension(state): Extension<Arc<AppState>>) -> impl IntoResponse {
    state.speed_pct.load(Ordering::Relaxed).to_string()
}

async fn set_speed(
    Path(percent): Path<u8>,
    Extension(state): Extension<Arc<AppState>>,
) -> impl IntoResponse {
    let clamped = clamp_speed_pct(percent);
    state.speed_pct.store(clamped, Ordering::Relaxed);
    println!("Speed set to {}% (PWM {})", clamped, speed_pct_to_pwm(clamped));
    clamped.to_string()
}

async fn get_ramp(Extension(state): Extension<Arc<AppState>>) -> impl IntoResponse {
    state.ramp_enabled.load(Ordering::Relaxed).to_string()
}

async fn set_ramp(
    Path(enabled): Path<String>,
    Extension(state): Extension<Arc<AppState>>,
) -> impl IntoResponse {
    let parsed = match enabled.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" => true,
        "false" | "0" | "off" => false,
        _ => return (StatusCode::BAD_REQUEST, "Invalid boolean").into_response(),
    };
    state.ramp_enabled.store(parsed, Ordering::Relaxed);
    println!("Ramp-up enabled: {}", parsed);
    (StatusCode::OK, parsed.to_string()).into_response()
}

// Handler to start or renew a movement lease with easy-start PWM ramp-up
async fn move_direction(
    Path(direction): Path<String>,
    Extension(state): Extension<Arc<AppState>>,
) -> impl IntoResponse {
    if direction == "s" {
        stop_movement(&state).await;
        send_udp_packet(b"s0\n").await;
        return (StatusCode::OK, "Stopped").into_response();
    }

    let dir_char = match direction.as_str() {
        "f" => 'f',
        "b" => 'b',
        "l" => 'l',
        "r" => 'r',
        "x" => 'x',
        "y" => 'y',
        _ => return (StatusCode::BAD_REQUEST, "Invalid direction").into_response(),
    };

    let started_new = {
        let mut active = state.active_move.lock().await;
        apply_move_command(
            &mut active,
            dir_char,
            Instant::now(),
            Duration::from_millis(MOVE_LEASE_TIMEOUT_MS),
        )
    };

    if started_new {
        println!("Started move direction {}", dir_char);
        state.notify.notify_one();
    }

    (StatusCode::OK, "Move lease active").into_response()
}

// Handler to stop any active movement
async fn stop_current_task(Extension(state): Extension<Arc<AppState>>) -> impl IntoResponse {
    let stopped = stop_movement(&state).await;
    // Always transmit an explicit stop packet as a safety guarantee
    send_udp_packet(b"s0\n").await;
    if stopped {
        "Current task stopped".into_response()
    } else {
        "No task was running".into_response()
    }
}

// Handler to stop movement and shut down the Raspberry Pi
async fn shutdown_pi(Extension(state): Extension<Arc<AppState>>) -> impl IntoResponse {
    stop_movement(&state).await;
    send_udp_packet(b"s0\n").await;
    println!("Shutdown requested via web UI.");

    // Delay briefly so the HTTP response flushes before the OS tears down networking
    spawn(async {
        sleep(Duration::from_millis(300)).await;
        let attempts: &[(&str, &[&str])] = &[
            ("shutdown", &["-h", "now"]),
            ("sudo", &["-n", "shutdown", "-h", "now"]),
            ("sudo", &["-n", "systemctl", "poweroff"]),
        ];

        for (program, args) in attempts {
            match Command::new(program).args(*args).status() {
                Ok(status) if status.success() => return,
                Ok(status) => eprintln!("{} {:?} exited with {}", program, args, status),
                Err(err) => eprintln!("Failed to run {} {:?}: {}", program, args, err),
            }
        }
        eprintln!("All shutdown commands failed.");
    });

    (StatusCode::OK, "Shutting down Raspberry Pi").into_response()
}

// Helper function to clear the active movement lease and wake the drive loop
async fn stop_movement(state: &Arc<AppState>) -> bool {
    let was_moving = {
        let mut active = state.active_move.lock().await;
        active.take().is_some()
    };
    if was_moving {
        println!("Stopping active movement");
        state.notify.notify_one();
    }
    was_moving
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_pct_clamps_to_safe_range() {
        assert_eq!(clamp_speed_pct(0), MIN_SPEED_PCT);
        assert_eq!(clamp_speed_pct(25), MIN_SPEED_PCT);
        assert_eq!(clamp_speed_pct(50), 50);
        assert_eq!(clamp_speed_pct(75), 75);
        assert_eq!(clamp_speed_pct(100), 100);
        assert_eq!(clamp_speed_pct(150), MAX_SPEED_PCT);
    }

    #[test]
    fn pwm_conversion_matches_expected_duty() {
        assert_eq!(speed_pct_to_pwm(50), 128);
        assert_eq!(speed_pct_to_pwm(75), 191);
        assert_eq!(speed_pct_to_pwm(100), 255);
    }

    #[test]
    fn ramp_starts_at_min_pwm_and_reaches_target() {
        let target = speed_pct_to_pwm(100);
        let steps: Vec<u8> = (1..=RAMP_STEPS)
            .map(|s| compute_ramp_pwm(target, s, true))
            .collect();
        assert_eq!(steps, vec![128, 159, 191, 223, 255]);

        // At minimum slider value (50% -> 128), ramp is a no-op
        let low_target = speed_pct_to_pwm(50);
        let low_steps: Vec<u8> = (1..=RAMP_STEPS)
            .map(|s| compute_ramp_pwm(low_target, s, true))
            .collect();
        assert_eq!(low_steps, vec![128, 128, 128, 128, 128]);
    }

    #[test]
    fn ramp_disabled_sends_target_immediately() {
        assert_eq!(compute_ramp_pwm(255, 1, false), 255);
        assert_eq!(compute_ramp_pwm(191, 1, false), 191);
        assert_eq!(compute_ramp_pwm(128, 1, false), 128);
    }

    #[test]
    fn same_direction_heartbeat_renews_lease_without_resetting_ramp() {
        let lease = Duration::from_millis(MOVE_LEASE_TIMEOUT_MS);
        let t0 = Instant::now();
        let mut active = None;

        assert!(apply_move_command(&mut active, 'f', t0, lease));
        assert_eq!(next_drive_impulse(&mut active, t0, 100, true), Some(('f', 128)));
        assert_eq!(
            next_drive_impulse(&mut active, t0 + Duration::from_millis(50), 100, true),
            Some(('f', 159))
        );

        // Heartbeat at 250 ms extends deadline without resetting ramp_step
        let t_hb = t0 + Duration::from_millis(250);
        assert!(!apply_move_command(&mut active, 'f', t_hb, lease));
        assert_eq!(
            next_drive_impulse(&mut active, t_hb + Duration::from_millis(50), 100, true),
            Some(('f', 191))
        );
        // Still alive past original t0 + 750 ms deadline thanks to renewal
        assert_eq!(
            next_drive_impulse(&mut active, t0 + Duration::from_millis(800), 100, true),
            Some(('f', 223))
        );
    }

    #[test]
    fn direction_change_resets_ramp_and_wakes_loop() {
        let lease = Duration::from_millis(MOVE_LEASE_TIMEOUT_MS);
        let t0 = Instant::now();
        let mut active = None;

        assert!(apply_move_command(&mut active, 'f', t0, lease));
        assert_eq!(next_drive_impulse(&mut active, t0, 100, true), Some(('f', 128)));
        assert_eq!(
            next_drive_impulse(&mut active, t0 + Duration::from_millis(50), 100, true),
            Some(('f', 159))
        );

        // Switching to 'l' starts a fresh ramp from MIN_PWM
        let t1 = t0 + Duration::from_millis(100);
        assert!(apply_move_command(&mut active, 'l', t1, lease));
        assert_eq!(next_drive_impulse(&mut active, t1, 100, true), Some(('l', 128)));
    }

    #[test]
    fn expired_lease_stops_and_clears_active_move() {
        let lease = Duration::from_millis(MOVE_LEASE_TIMEOUT_MS);
        let t0 = Instant::now();
        let mut active = None;

        assert!(apply_move_command(&mut active, 'f', t0, lease));
        assert_eq!(
            next_drive_impulse(&mut active, t0 + Duration::from_millis(749), 100, false),
            Some(('f', 255))
        );
        // At or after t0 + 750 ms, lease expires and clears state
        assert_eq!(
            next_drive_impulse(&mut active, t0 + Duration::from_millis(750), 100, false),
            None
        );
        assert!(active.is_none());
    }
}
