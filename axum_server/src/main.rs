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
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    sync::{oneshot, Mutex},
    task::{spawn, JoinHandle},
    time::sleep,
};

const UDP_TARGET_ADDR: &str = "127.0.0.1:12345";
const IMPULSE_INTERVAL_MS: u64 = 50;

const MIN_SPEED_PCT: u8 = 50;
const MAX_SPEED_PCT: u8 = 100;
const DEFAULT_SPEED_PCT: u8 = 100;

// Easy-start ramp: first 5 impulses (5 * 50 ms = 250 ms) ramp from MIN_PWM up to target PWM.
const RAMP_STEPS: u32 = 5;
const MIN_PWM: u8 = 128; // 50% PWM — matches MIN_SPEED_PCT on the slider

// Shared state to track the current background movement task and speed settings
struct AppState {
    current_task: Mutex<Option<JoinHandle<()>>>,
    stop_signal: Mutex<Option<oneshot::Sender<()>>>,
    speed_pct: AtomicU8,
    ramp_enabled: AtomicBool,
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

#[tokio::main]
async fn main() {
    // Initialize shared state
    let state = Arc::new(AppState {
        current_task: Mutex::new(None),
        stop_signal: Mutex::new(None),
        speed_pct: AtomicU8::new(DEFAULT_SPEED_PCT),
        ramp_enabled: AtomicBool::new(true),
    });

    // Build the application with routes
    let app = Router::new()
        .route("/", get(home))
        .route("/move/:direction", post(move_direction))
        .route("/stop", post(stop_current_task))
        .route("/speed", get(get_speed))
        .route("/speed/:percent", post(set_speed))
        .route("/ramp", get(get_ramp))
        .route("/ramp/:enabled", post(set_ramp))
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

// Handler to start a movement task with easy-start PWM ramp-up
async fn move_direction(
    Path(direction): Path<String>,
    Extension(state): Extension<Arc<AppState>>,
) -> impl IntoResponse {
    if direction == "s" {
        stop_current_task_helper(&state).await;
        send_udp_packet(b"s0\n").await;
        return (StatusCode::OK, "Stopped").into_response();
    }

    if !matches!(direction.as_str(), "f" | "b" | "l" | "r" | "x" | "y") {
        return (StatusCode::BAD_REQUEST, "Invalid direction").into_response();
    }

    // Stop any existing task before starting a new one
    stop_current_task_helper(&state).await;

    // Create a new stop signal
    let (tx, rx) = oneshot::channel();
    let task_state = Arc::clone(&state);

    // Spawn a new background task
    let handle = spawn(async move {
        let mut stop_rx = rx;
        let socket = UdpSocket::bind("0.0.0.0:0").await.unwrap();
        let target_addr = UDP_TARGET_ADDR.parse::<SocketAddr>().unwrap();
        let mut step: u32 = 0;

        println!("Task received move direction {}", direction);

        loop {
            tokio::select! {
                _ = &mut stop_rx => {
                    let _ = socket.send_to(b"s0\n", &target_addr).await;
                    println!("Task received stop signal.");
                    break;
                }
                _ = async {
                    let speed_pct = task_state.speed_pct.load(Ordering::Relaxed);
                    let ramp_enabled = task_state.ramp_enabled.load(Ordering::Relaxed);
                    let target_pwm = speed_pct_to_pwm(speed_pct);
                    step = (step + 1).min(RAMP_STEPS);
                    let pwm = compute_ramp_pwm(target_pwm, step, ramp_enabled);

                    let payload = format!("{direction}{pwm}\n");
                    let _ = socket.send_to(payload.as_bytes(), &target_addr).await;
                    sleep(Duration::from_millis(IMPULSE_INTERVAL_MS)).await;
                } => {}
            }
        }
        println!("Task stopped.");
    });

    // Save the new task handle and stop signal in the state
    let mut current_task = state.current_task.lock().await;
    let mut stop_signal = state.stop_signal.lock().await;
    *current_task = Some(handle);
    *stop_signal = Some(tx);

    (StatusCode::OK, "Move task started").into_response()
}

// Handler to stop the current task
async fn stop_current_task(Extension(state): Extension<Arc<AppState>>) -> impl IntoResponse {
    let stopped = stop_current_task_helper(&state).await;
    // Always transmit an explicit stop packet as a safety guarantee
    send_udp_packet(b"s0\n").await;
    if stopped {
        "Current task stopped".into_response()
    } else {
        "No task was running".into_response()
    }
}

// Helper function to stop the current task if it's running
async fn stop_current_task_helper(state: &Arc<AppState>) -> bool {
    println!("Attempting to stop current task");
    let mut stop_signal = state.stop_signal.lock().await;
    if let Some(tx) = stop_signal.take() {
        let _ = tx.send(());
    }

    let mut current_task = state.current_task.lock().await;
    if let Some(handle) = current_task.take() {
        let _ = handle.await;
        return true;
    }
    false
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
}
