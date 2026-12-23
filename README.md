# scoutbot

Remote-controlled 4-wheel mecanum robot powered by a Raspberry Pi (Rust Axum web UI + Python UDP-to-serial bridge) and an Arduino L298N motor controller.

## Speed Control & Easy Start

- **Protocol:** `axum_server` sends newline-delimited commands every `50 ms` over UDP (`127.0.0.1:12345`) to `server.py`, which forwards them over serial (`9600` baud) to `driver.ino`:
  - Movement: `<dir><pwm>\n` (e.g. `f191\n`, `l128\n`), where `<dir>` is `f`, `b`, `l`, `r`, `x`, `y` and `<pwm>` is `0..255`.
  - Stop: `s0\n` (also triggered automatically by `axum_server` if no client heartbeat arrives for `750 ms`, and by the Arduino watchdog if no serial command arrives for `150 ms`).
  - Client heartbeat: while a movement button or key is held, `index.html` renews `POST /move/<dir>` every `250 ms` (extended in-place on the server without resetting the ramp) and aborts any in-flight move request before sending `POST /stop` on release.
- **Speed slider:** `50%`–`100%` (with quick presets `50%`, `65%`, `80%`, `100%`) to avoid stalling L298N + mecanum wheels at very low duty cycles.
- **Easy start (toggleable in UI):** When enabled, each new move ramps PWM over the first 5 impulses (`250 ms`) starting from the slider's `50%` minimum (`128` PWM) up to the slider's target PWM (so at `50%` the ramp is a no-op). When toggled off, commands jump straight to the slider's target PWM (e.g. `255` at `100%`).

## Keyboard Controls

The web controller UI (`axum_server/index.html`) supports keyboard driving in addition to the on-screen pointer buttons:

| Key | Action | Command |
|---|---|---|
| `W` | Forward | `f` |
| `S` | Backward | `b` |
| `A` | Strafe Left | `l` |
| `D` | Strafe Right | `r` |
| `Q` | Yaw Left | `x` |
| `E` | Yaw Right | `y` |
| `Space` | Stop | `s` (`/stop`) |

- Holding a movement key sends a single move command (key repeats are ignored) and automatically sends `/stop` when released.
- Switching tabs or losing browser window focus automatically sends `/stop` for safety.
- Shortcuts are ignored when typing in text inputs and `Space` will not unintentionally toggle controls or scroll the page.

## Compiling and Flashing the Arduino (`driver.ino`)

> **Important:** If you are flashing directly from the Raspberry Pi, stop `server.py` first so `/dev/ttyACM0` is not locked by the serial bridge.

### Option A: Using `arduino-cli` (Raspberry Pi, macOS, or Linux)

1. **Install `arduino-cli`** (if not already installed):
   ```bash
   # macOS (Homebrew)
   brew install arduino-cli

   # Raspberry Pi / Linux
   curl -fsSL https://raw.githubusercontent.com/arduino/arduino-cli/master/install.sh | sh
   ```

2. **Install the AVR board core** (for Arduino Uno / Nano / Mega):
   ```bash
   arduino-cli core update-index
   arduino-cli core install arduino:avr
   ```

3. **Find the connected board's port and FQBN:**
   ```bash
   arduino-cli board list
   ```
   Typical values:
   - **Port:** `/dev/ttyACM0` (Linux/Raspberry Pi) or `/dev/tty.usbmodem*` (macOS)
   - **FQBN:** `arduino:avr:uno` (Arduino Uno), `arduino:avr:nano` (Nano), or `arduino:avr:mega` (Mega)

4. **Compile and upload `driver.ino`:**
   `arduino-cli` expects the sketch file to live inside a folder with the same name (`driver/driver.ino`). You can stage a temporary sketch directory and flash in one go:
   ```bash
   mkdir -p /tmp/driver && cp driver.ino /tmp/driver/driver.ino
   arduino-cli compile --fqbn arduino:avr:uno /tmp/driver
   arduino-cli upload -p /dev/ttyACM0 --fqbn arduino:avr:uno /tmp/driver
   ```
   *(Replace `arduino:avr:uno` and `/dev/ttyACM0` with the FQBN and port from step 3.)*

5. **Restart `server.py`** (if you stopped it on the Raspberry Pi) and test with the web UI or `arduino_controller.py`.

### Option B: Using Arduino IDE

1. Open [driver.ino](driver.ino) in **Arduino IDE** (when prompted to move it into a `driver` sketch folder, you can copy it into a local sketch folder or open a copy).
2. Select your board under **Tools → Board** (e.g. **Arduino Uno**).
3. Select the serial port under **Tools → Port** (e.g. `/dev/ttyACM0` or `/dev/tty.usbmodem*`).
4. Click **Verify** (✓) to compile, then **Upload** (→) to flash.
5. *(Optional)* Open **Tools → Serial Monitor** at **9600 baud** with **Newline** line ending and send `f150` or `s0` to verify motor response (raise the wheels off the ground first).
