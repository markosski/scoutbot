import serial

# Configure the serial port
ser = serial.Serial(
    port='/dev/tty.usbmodem14201',  # Replace with your port name
    baudrate=9600        # Match the device's baud rate
)

while True:
    user_input = input("Enter movement + optional PWM (e.g. f192, l140, s): ").strip()
    if user_input:
        ser.write(bytes(user_input + "\n", 'utf-8'))
