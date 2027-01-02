// Blinks the LED on PB1 from a timer interrupt, so the main loop is free for other work.

#include <avr/interrupt.h>
#include <avr/io.h>

#define LED PB1

// Register names differ between chips.
#if !defined(TCCR0B) && defined(TCCR0A)
#define TCCR0B TCCR0A
#elif !defined(TCCR0B)
#define TCCR0B TCCR0
#endif
#ifndef TIMSK0
#define TIMSK0 TIMSK
#endif
#ifndef TIMER0_OVF_vect
#define TIMER0_OVF_vect TIM0_OVF_vect
#endif

// The timer counts to 256 with the clock divided by 64.
#define OVERFLOWS_PER_SECOND (F_CPU / 64 / 256)

ISR(TIMER0_OVF_vect)
{
    static uint16_t count;
    if (++count >= OVERFLOWS_PER_SECOND / 2) {
        count = 0;
        PORTB ^= _BV(LED);
    }
}

int main(void)
{
    DDRB |= _BV(LED);
#if defined(__AVR_ATmega64__) || defined(__AVR_ATmega128__) || defined(__AVR_ATmega128A__) || defined(__AVR_ATmega64A__)
    TCCR0B = _BV(CS02);
#else
    TCCR0B = _BV(CS01) | _BV(CS00);
#endif
    TIMSK0 |= _BV(TOIE0);
    sei();
    while (1) {
    }
}
