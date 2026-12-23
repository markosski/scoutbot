# Web streaming example
# Source code from the official PiCamera package
# http://picamera.readthedocs.io/en/latest/recipes2.html#web-streaming

import io
import json
import os
import logging
import socketserver
from threading import Condition, Lock
from http import server

try:
    import picamera2
    from picamera2.outputs import FileOutput
    from libcamera import Transform
except ImportError:  # Allows importing helpers for unit tests off-Pi
    picamera2 = None
    FileOutput = None
    Transform = None

# Supported libcamera ISP controls: api_key -> (libcamera_name, min_val, max_val, default_val)
CAMERA_CONTROL_SPECS = {
    "contrast": ("Contrast", 0.0, 3.0, 1.0),
    "sharpness": ("Sharpness", 0.0, 8.0, 1.0),
    "brightness": ("Brightness", -0.5, 0.5, 0.0),
    "saturation": ("Saturation", 0.0, 3.0, 1.0),
}


def default_camera_controls():
    return {key: spec[3] for key, spec in CAMERA_CONTROL_SPECS.items()}


def clamp_camera_controls(updates):
    """Validate and clamp a dict of control updates. Returns (clamped_dict, libcamera_dict)."""
    if not isinstance(updates, dict):
        raise ValueError("Controls payload must be a JSON object")

    clamped = {}
    libcamera_controls = {}
    for key, raw_value in updates.items():
        if key not in CAMERA_CONTROL_SPECS:
            continue
        if isinstance(raw_value, bool) or not isinstance(raw_value, (int, float)):
            raise ValueError(f"Control '{key}' must be a number")
        lc_name, min_val, max_val, _ = CAMERA_CONTROL_SPECS[key]
        val = max(min_val, min(max_val, float(raw_value)))
        val = round(val, 3)
        clamped[key] = val
        libcamera_controls[lc_name] = val
    return clamped, libcamera_controls


class CameraControlsManager:
    """Thread-safe holder and applier for live libcamera ISP controls."""

    def __init__(self, camera=None, initial=None):
        self._camera = camera
        self._lock = Lock()
        self._values = default_camera_controls()
        if initial:
            self.update(initial)

    def get(self):
        with self._lock:
            return dict(self._values)

    def update(self, updates):
        clamped, lc_controls = clamp_camera_controls(updates)
        with self._lock:
            if lc_controls and self._camera is not None:
                self._camera.set_controls(lc_controls)
            self._values.update(clamped)
            return dict(self._values)

    def reset(self):
        return self.update(default_camera_controls())

PAGE="""\
<html>
<head>
<title>Raspberry Pi - Surveillance Camera</title>
</head>
<body>
<center><h1>Raspberry Pi - Surveillance Camera</h1></center>
<center><img src="stream.mjpg" style="max-width: 100%; height: auto;"></center>
</body>
</html>
"""

class StreamingOutput(object):
    def __init__(self):
        self.frame = None
        self.buffer = io.BytesIO()
        self.condition = Condition()

    def write(self, buf):
        if buf.startswith(b'\xff\xd8'):
            # New frame, copy the existing buffer's content and notify all
            # clients it's available
            self.buffer.truncate()
            with self.condition:
                self.frame = self.buffer.getvalue()
                self.condition.notify_all()
            self.buffer.seek(0)
        return self.buffer.write(buf)
        
class StreamingOutputBuffered(io.BufferedIOBase):
    def __init__(self):
        self.frame = None
        self.condition = Condition()
        
    def write(self, buf):
        with self.condition:
            self.frame = buf
            self.condition.notify_all()

class StreamingHandler(server.BaseHTTPRequestHandler):
    def _send_cors_headers(self):
        self.send_header('Access-Control-Allow-Origin', '*')
        self.send_header('Access-Control-Allow-Methods', 'GET, POST, OPTIONS')
        self.send_header('Access-Control-Allow-Headers', 'Content-Type')

    def _send_json(self, status_code, payload):
        body = json.dumps(payload).encode('utf-8')
        self.send_response(status_code)
        self._send_cors_headers()
        self.send_header('Content-Type', 'application/json')
        self.send_header('Cache-Control', 'no-cache')
        self.send_header('Content-Length', len(body))
        self.end_headers()
        self.wfile.write(body)

    def do_OPTIONS(self):
        if self.path in ('/controls', '/controls/reset'):
            self.send_response(204)
            self._send_cors_headers()
            self.end_headers()
        else:
            self.send_error(404)
            self.end_headers()

    def do_GET(self):
        if self.path == '/':
            self.send_response(301)
            self.send_header('Location', '/index.html')
            self.end_headers()
        elif self.path == '/index.html':
            content = PAGE.encode('utf-8')
            self.send_response(200)
            self.send_header('Content-Type', 'text/html')
            self.send_header('Content-Length', len(content))
            self.end_headers()
            self.wfile.write(content)
        elif self.path == '/controls':
            self._send_json(200, self.server.controls_manager.get())
        elif self.path == '/stream.mjpg':
            stream_output = self.server.stream_output
            self.send_response(200)
            self.send_header('Age', 0)
            self.send_header('Cache-Control', 'no-cache, private')
            self.send_header('Pragma', 'no-cache')
            self.send_header('Content-Type', 'multipart/x-mixed-replace; boundary=FRAME')
            self.end_headers()
            try:
                while True:
                    with stream_output.condition:
                        stream_output.condition.wait()
                        frame = stream_output.frame
                    self.wfile.write(b'--FRAME\r\n')
                    self.send_header('Content-Type', 'image/jpeg')
                    self.send_header('Content-Length', len(frame))
                    self.end_headers()
                    self.wfile.write(frame)
                    self.wfile.write(b'\r\n')
            except Exception as e:
                logging.warning(
                    'Removed streaming client %s: %s',
                    self.client_address, str(e))
        else:
            self.send_error(404)
            self.end_headers()

    def do_POST(self):
        if self.path == '/controls/reset':
            try:
                updated = self.server.controls_manager.reset()
                self._send_json(200, updated)
            except Exception as e:
                logging.exception("Failed to reset camera controls")
                self._send_json(500, {"error": str(e)})
            return

        if self.path == '/controls':
            try:
                content_length = int(self.headers.get('Content-Length', '0'))
            except ValueError:
                self._send_json(400, {"error": "Invalid Content-Length"})
                return

            if content_length <= 0 or content_length > 4096:
                self._send_json(400, {"error": "Invalid request body size"})
                return

            raw_body = self.rfile.read(content_length)
            try:
                payload = json.loads(raw_body.decode('utf-8'))
            except (UnicodeDecodeError, json.JSONDecodeError):
                self._send_json(400, {"error": "Invalid JSON body"})
                return

            try:
                updated = self.server.controls_manager.update(payload)
            except ValueError as e:
                self._send_json(400, {"error": str(e)})
                return
            except Exception as e:
                logging.exception("Failed to apply camera controls")
                self._send_json(500, {"error": str(e)})
                return

            self._send_json(200, updated)
            return

        self.send_error(404)
        self.end_headers()

class StreamingServer(socketserver.ThreadingMixIn, server.HTTPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, server_address, handler_class, stream_output=None, controls_manager=None):
        self.stream_output = stream_output
        self.controls_manager = controls_manager or CameraControlsManager()
        super().__init__(server_address, handler_class)

def select_full_fov_mode(camera):
    """Pick the fastest sensor mode covering the full active sensor area."""
    modes = getattr(camera, "sensor_modes", None) or []
    if not modes:
        return None
    return max(
        modes,
        key=lambda m: (
            m["crop_limits"][2] * m["crop_limits"][3],
            m.get("fps", 0),
        ),
    )


def compute_main_size(sensor_size, target_width=640):
    """Scale sensor_size to target_width while preserving native aspect ratio (even dims)."""
    sensor_w, sensor_h = sensor_size
    width = min(target_width, sensor_w)
    width = max(2, (width // 2) * 2)
    height = max(2, int(round(width * sensor_h / sensor_w / 2)) * 2)
    return (width, height)


def create_full_fov_video_config(camera, target_width=640, transform=None):
    mode = select_full_fov_mode(camera)
    kwargs = {}
    if transform is not None:
        kwargs["transform"] = transform

    if mode is None:
        main_size = compute_main_size(camera.sensor_resolution, target_width)
        return camera.create_video_configuration(main={"size": main_size}, **kwargs), None

    main_size = compute_main_size(mode["size"], target_width)
    try:
        config = camera.create_video_configuration(
            main={"size": main_size},
            sensor={"output_size": mode["size"]},
            **kwargs,
        )
    except TypeError:
        # Fallback for older picamera2 versions without the `sensor` kwarg
        config = camera.create_video_configuration(
            main={"size": main_size},
            raw={"size": mode["size"]},
            **kwargs,
        )
    return config, mode


def main():
    logging.basicConfig(level=logging.INFO)

    # Mounted upside down by default; set CAMERA_FLIP_180=0 to disable 180° flip.
    flip_180 = os.environ.get("CAMERA_FLIP_180", "1").lower() in ("1", "true", "yes")
    camera_transform = Transform(hflip=1, vflip=1) if flip_180 else Transform()

    with picamera2.Picamera2() as camera:
        config, selected_mode = create_full_fov_video_config(
            camera,
            target_width=640,
            transform=camera_transform,
        )
        camera.configure(config)
        logging.info(
            "Camera configured: sensor_resolution=%s selected_mode=%s main=%s flip_180=%s",
            camera.sensor_resolution,
            selected_mode["size"] if selected_mode else None,
            config["main"]["size"],
            flip_180,
        )

        controls_manager = CameraControlsManager(camera=camera)
        encoder = picamera2.encoders.MJPEGEncoder(bitrate=10000000)
        stream_output = StreamingOutputBuffered()
        camera.start_recording(encoder, FileOutput(stream_output))
        try:
            address = ('0.0.0.0', 8000)
            httpd = StreamingServer(
                address,
                StreamingHandler,
                stream_output=stream_output,
                controls_manager=controls_manager,
            )
            httpd.serve_forever()
        finally:
            camera.stop_recording()


if __name__ == "__main__":
    main()
