// Blinks the LED. On most Arduino boards it is connected to PB5.

#include <avr/io.h>
#include <util/delay.h>

// Small chips use PB5 as the reset pin.
#if defined(PB5) && RAMEND > 0x2FF
#define LED PB5
#else
#define LED PB1
#endif

int main(void)
{
    DDRB |= _BV(LED);
    while (1) {
        PORTB ^= _BV(LED);
        _delay_ms(500);
    }
}
