#define enA 9
#define inRR1 6  // RL motor 1
#define inRR2 7  // RL motor 1
#define inRL1 4  // RR motor 2
#define inRL2 5  // RR motor 2
#define inFL1 10 // FL motor
#define inFL2 11 // FL motor
#define inFR1 12 // FR motor
#define inFR2 13 // FR motor

const unsigned long COMMAND_TIMEOUT_MS = 150;
const int DEFAULT_PWM = 191; // ~75% fallback if a command arrives without PWM

unsigned long lastCommandMs = 0;
int pwmOutput = 0;
char receivedChar = 's';

char cmdBuf[16];
uint8_t cmdIdx = 0;

void setup() {
  Serial.begin(9600);

  pinMode(enA, OUTPUT);
  pinMode(inRL1, OUTPUT);
  pinMode(inRL2, OUTPUT);
  pinMode(inRR1, OUTPUT);
  pinMode(inRR2, OUTPUT);
  pinMode(inFL1, OUTPUT);
  pinMode(inFL2, OUTPUT);
  pinMode(inFR1, OUTPUT);
  pinMode(inFR2, OUTPUT);

  analogWrite(enA, 0);
  stop();
}

bool isValidCommand(char c) {
  return c == 'f' || c == 'b' || c == 'l' || c == 'r' ||
         c == 'x' || c == 'y' || c == 's';
}

// Parses newline-delimited commands like "f192\n", "l128\n", "s0\n".
// Also accepts bare single-character commands like "f\n" or "s\n".
void processCommandLine(const char* line) {
  if (line[0] == '\0') {
    return;
  }

  char cmd = line[0];
  if (!isValidCommand(cmd)) {
    return;
  }

  int pwm = (cmd == 's') ? 0 : DEFAULT_PWM;
  if (line[1] != '\0') {
    pwm = atoi(line + 1);
    if (pwm < 0) pwm = 0;
    if (pwm > 255) pwm = 255;
  }

  receivedChar = cmd;
  pwmOutput = (cmd == 's') ? 0 : pwm;
  lastCommandMs = millis();
}

void recvInfo() {
  while (Serial.available() > 0) {
    char c = Serial.read();
    if (c == '\n' || c == '\r') {
      if (cmdIdx > 0) {
        cmdBuf[cmdIdx] = '\0';
        processCommandLine(cmdBuf);
        cmdIdx = 0;
      }
    } else if (cmdIdx < sizeof(cmdBuf) - 1) {
      cmdBuf[cmdIdx++] = c;
    } else {
      // Buffer overflow guard: discard malformed line
      cmdIdx = 0;
    }
  }
}

void loop() {
  recvInfo();

  if (receivedChar != 's' && (millis() - lastCommandMs > COMMAND_TIMEOUT_MS)) {
    receivedChar = 's';
    pwmOutput = 0;
  }

  if (receivedChar == 's' || pwmOutput == 0) {
    analogWrite(enA, 0);
    stop();
  } else {
    analogWrite(enA, pwmOutput); // Send PWM signal to L298N Enable pin
    if (receivedChar == 'f') {
      straight(false);
    } else if (receivedChar == 'b') {
      straight(true);
    } else if (receivedChar == 'x') {
      yleft();
    } else if (receivedChar == 'y') {
      yright();
    } else if (receivedChar == 'l') {
      left();
    } else if (receivedChar == 'r') {
      right();
    }
  }
}

void stop() {
  digitalWrite(inRL1, LOW);
  digitalWrite(inRL2, LOW);
  digitalWrite(inRR1, LOW);
  digitalWrite(inRR2, LOW);

  digitalWrite(inFL1, LOW);
  digitalWrite(inFL2, LOW);
  digitalWrite(inFR1, LOW);
  digitalWrite(inFR2, LOW);
}

void straight(bool reverse) {
  RL(reverse);
  RR(reverse);
  FL(reverse);
  FR(reverse);
}

void left() {
  FL(true);
  RL(false);
  FR(false);
  RR(true);
}

void right() {
  FL(false);
  RL(true);
  FR(true);
  RR(false);
}

void yleft() {
  FL(true);
  RL(true);
  FR(false);
  RR(false);
}

void yright() {
  FL(false);
  RL(false);
  FR(true);
  RR(true);
}

void RL(bool reverse) {
  int x1 = HIGH;
  int x2 = LOW;
  if (reverse == true) {
    x1 = LOW;
    x2 = HIGH;
  }

  digitalWrite(inRL1, x1);
  digitalWrite(inRL2, x2);
}

void RR(bool reverse) {
  int x1 = HIGH;
  int x2 = LOW;
  if (reverse == true) {
    x1 = LOW;
    x2 = HIGH;
  }

  digitalWrite(inRR1, x1);
  digitalWrite(inRR2, x2);
}

void FL(bool reverse) {
  int x1 = HIGH;
  int x2 = LOW;
  if (reverse == true) {
    x1 = LOW;
    x2 = HIGH;
  }

  digitalWrite(inFL1, x1);
  digitalWrite(inFL2, x2);
}

void FR(bool reverse) {
  int x1 = HIGH;
  int x2 = LOW;
  if (reverse == true) {
    x1 = LOW;
    x2 = HIGH;
  }

  digitalWrite(inFR1, x1);
  digitalWrite(inFR2, x2);
}
