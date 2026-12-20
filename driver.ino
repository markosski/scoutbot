#define enA 9
#define inRR1 6 // RL motor 1
#define inRR2 7 // RL motor 1
#define inRL1 4 // RR motor 2
#define inRL2 5 // RR motor 2
#define inFL1 10 // RR motor 2
#define inFL2 11 // RR motor 2
#define inFR1 12 // RR motor 2
#define inFR2 13 // RR motor 2

int moveDelay = 0;
int loopDelay = 50;
int timeout = 100;
int millisPassed = 0;
int pwmOutput = 255;

char receivedChar = 's';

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
}

void recvInfo() {
  if (Serial.available() > 0) {
    receivedChar = Serial.read();
    millisPassed = millis();
  }
}

void loop() {
  recvInfo();
  analogWrite(enA, pwmOutput); // Send PWM signal to L298N Enable pin

  if (receivedChar == 'f') {
    straight(false);
    delay(moveDelay);
  } else if (receivedChar == 'b') {
    straight(true);
    delay(moveDelay);
  } else if (receivedChar == 'x') {
    yleft();
    delay(moveDelay);
  } else if (receivedChar == 'y') {
    yright();
    delay(moveDelay);
  } else if (receivedChar == 'l') {
    left();
    delay(moveDelay);
  } else if (receivedChar == 'r') {
    right();
    delay(moveDelay);
  } else if (receivedChar == 's') {
    stop();
    delay(moveDelay);
  }
  delay(loopDelay);

  int elapsed = millis() - millisPassed;

  if (elapsed > timeout) {
    receivedChar = 's';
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