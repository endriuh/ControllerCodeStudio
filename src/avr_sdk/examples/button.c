// Lights the LED on PB1 while the button between PB0 and GND is pressed.

#include <avr/io.h>

#define BUTTON PB0
#define LED PB1

int main(void)
{
    DDRB |= _BV(LED);
    // The internal pull-up resistor: the pin reads 1 until the button connects it to GND.
    PORTB |= _BV(BUTTON);
    while (1) {
        if (PINB & _BV(BUTTON)) {
            PORTB &= ~_BV(LED);
        } else {
            PORTB |= _BV(LED);
        }
    }
}
