// Prints a text every second. Set the monitor to 9600 baud, which is the default.

#include <avr/io.h>
#include <util/delay.h>

#define BAUD 9600

#if defined(UDR0) || defined(UDR)

#include <util/setbaud.h>

// Older chips have the same registers without the number.
#ifndef UBRR0H
#undef UDR0
#define UDR0 UDR
#define UBRR0H UBRRH
#define UBRR0L UBRRL
#define UCSR0A UCSRA
#define UCSR0B UCSRB
#define U2X0 U2X
#define UDRE0 UDRE
#define TXEN0 TXEN
#endif

static void uart_init(void)
{
    // The default format after a reset is 8 data bits, no parity, 1 stop bit.
    UBRR0H = UBRRH_VALUE;
    UBRR0L = UBRRL_VALUE;
#if USE_2X
    UCSR0A |= _BV(U2X0);
#endif
    UCSR0B = _BV(TXEN0);
}

static void uart_write(char c)
{
    while (!(UCSR0A & _BV(UDRE0))) {
    }
    UDR0 = c;
}

#else

// This chip has no UART, so the program makes the signal itself. Connect PB1 to the RX pin of a USB-UART adapter.
#define TX PB1

static void uart_init(void)
{
    PORTB |= _BV(TX);
    DDRB |= _BV(TX);
}

static void uart_write(char c)
{
    // The start bit, 8 data bits and the stop bit.
    for (uint16_t bits = ((uint8_t)c << 1) | 0x200; bits; bits >>= 1) {
        if (bits & 1) {
            PORTB |= _BV(TX);
        } else {
            PORTB &= ~_BV(TX);
        }
        _delay_us(1000000.0 / BAUD);
    }
}

#endif

static void uart_print(const char *text)
{
    while (*text) {
        uart_write(*text++);
    }
}

int main(void)
{
    uart_init();
    while (1) {
        uart_print("Hello from AVR!\r\n");
        _delay_ms(1000);
    }
}
