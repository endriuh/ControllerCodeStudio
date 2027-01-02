//! Code templates: a shortcut at the beginning of a line expanded with the Tab key, with places to fill in.

use crate::code::{self, Scope};
use crate::highlight::{self, Lang};
use crate::idf::Family;
use crate::style::CodeStyle;
use std::ops::Range;

/// The template content. `${1:text}` is the first place to fill in, `$1` its repetition, and `$0` the final cursor place. A tab means an
/// indentation, and `^` the `case` indentation, which depends on the style.
#[derive(Debug, PartialEq)]
pub struct Snippet {
    pub key: &'static str,
    /// In a function or outside it. The same shortcut can have both forms, e.g. a task function and starting the task.
    scope: Scope,
    headers: &'static [&'static str],
    body: &'static str,
}

const fn snippet(key: &'static str, scope: Scope, headers: &'static [&'static str], body: &'static str) -> Snippet {
    Snippet { key, scope, headers, body }
}

const LOG: &str = "\"esp_log.h\"";
const TASK: &str = "\"freertos/task.h\"";
const TIMER: &str = "\"esp_timer.h\"";
const GPIO: &str = "\"driver/gpio.h\"";
const I2C: &str = "\"driver/i2c_master.h\"";
const NVS: &str = "\"nvs_flash.h\"";

/// The comments go into the user's code, so they are in English. Names from both forms of a template match each other. Structures are
/// zeroed and filled in one by one: in C++ ESP-IDF treats a `{.field = …}` list without all the fields as an error.
const ALL: &[Snippet] = &[
    snippet("for", Scope::Function, &[], "for (int ${1:i} = 0; $1 < ${2:count}; $1++) {\n\t$0\n}"),
    snippet("while", Scope::Function, &[], "while (${1:condition}) {\n\t$0\n}"),
    snippet("do", Scope::Function, &[], "do {\n\t$0\n} while (${1:condition});"),
    snippet("if", Scope::Function, &[], "if (${1:condition}) {\n\t$0\n}"),
    snippet("switch", Scope::Function, &[], "switch (${1:value}) {\n^case ${2:0}:\n^\t$0\n^\tbreak;\n^default:\n^\tbreak;\n}"),
    snippet("struct", Scope::File, &[], "typedef struct {\n\t$0\n} ${1:name}_t;"),
    snippet("enum", Scope::File, &[], "typedef enum {\n\t${2:FIRST},$0\n} ${1:name}_t;"),
    snippet("log", Scope::File, &[LOG], "static const char *TAG = \"${1:main}\";$0"),
    snippet("log", Scope::Function, &[LOG], "ESP_LOGI(TAG, \"${1:message}\");$0"),
    snippet("delay", Scope::Function, &[TASK], "vTaskDelay(pdMS_TO_TICKS(${1:1000}));$0"),
    snippet(
        "task", Scope::File, &[TASK],
        "static void ${1:my_task}(void *arg) {\n\twhile (1) {\n\t\t$0\n\t\tvTaskDelay(pdMS_TO_TICKS(${2:1000}));\n\t}\n}",
    ),
    snippet("task", Scope::Function, &[TASK], "xTaskCreate(${1:my_task}, \"$1\", ${2:4096}, NULL, ${3:5}, NULL);$0"),
    snippet("timer", Scope::File, &[TIMER], "static void ${1:my_timer}_callback(void *arg) {\n\t$0\n}"),
    snippet(
        "timer", Scope::Function, &[TIMER],
        "esp_timer_create_args_t ${1:my_timer}_args = {};\n$1_args.callback = $1_callback;\n$1_args.name = \"$1\";\n\
         esp_timer_handle_t $1 = NULL;\n\
         ESP_ERROR_CHECK(esp_timer_create(&$1_args, &$1));\n\
         // The period is in microseconds.\n\
         ESP_ERROR_CHECK(esp_timer_start_periodic($1, ${2:1000000}));$0",
    ),
    snippet(
        "isr", Scope::File, &["\"esp_attr.h\""],
        "// Runs in an interrupt: keep it short and do not use blocking functions.\n\
         static void IRAM_ATTR ${1:button}_isr(void *arg) {\n\t$0\n}",
    ),
    snippet(
        "isr", Scope::Function, &[GPIO],
        "gpio_config_t ${1:button}_config = {};\n$1_config.pin_bit_mask = 1ULL << ${2:GPIO_NUM_4};\n\
         $1_config.mode = GPIO_MODE_INPUT;\n$1_config.pull_up_en = GPIO_PULLUP_ENABLE;\n\
         $1_config.intr_type = ${3:GPIO_INTR_NEGEDGE};\n\
         ESP_ERROR_CHECK(gpio_config(&$1_config));\n\
         // Install the service only once in the program.\n\
         ESP_ERROR_CHECK(gpio_install_isr_service(0));\n\
         ESP_ERROR_CHECK(gpio_isr_handler_add($2, $1_isr, NULL));$0",
    ),
    snippet(
        "i2c", Scope::File, &[I2C],
        "static i2c_master_dev_handle_t ${1:sensor};\n\n\
         static void $1_init(void) {\n\
         \ti2c_master_bus_config_t bus_config = {};\n\tbus_config.i2c_port = I2C_NUM_0;\n\
         \tbus_config.sda_io_num = ${2:GPIO_NUM_21};\n\tbus_config.scl_io_num = ${3:GPIO_NUM_22};\n\
         \tbus_config.clk_source = I2C_CLK_SRC_DEFAULT;\n\tbus_config.glitch_ignore_cnt = 7;\n\
         \tbus_config.flags.enable_internal_pullup = 1;\n\
         \ti2c_master_bus_handle_t bus = NULL;\n\
         \tESP_ERROR_CHECK(i2c_new_master_bus(&bus_config, &bus));\n\n\
         \ti2c_device_config_t device_config = {};\n\tdevice_config.dev_addr_length = I2C_ADDR_BIT_LEN_7;\n\
         \tdevice_config.device_address = ${4:0x3C};\n\tdevice_config.scl_speed_hz = ${5:100000};\n\
         \tESP_ERROR_CHECK(i2c_master_bus_add_device(bus, &device_config, &$1));$0\n}",
    ),
    snippet(
        "i2c", Scope::Function, &[I2C],
        "// Write the register address, then read its value. The timeout is in milliseconds.\n\
         const uint8_t ${1:reg} = ${2:0x00};\nuint8_t ${3:data}[${4:1}];\n\
         ESP_ERROR_CHECK(i2c_master_transmit_receive(${5:sensor}, &$1, 1, $3, sizeof($3), 100));$0",
    ),
    snippet(
        "nvs", Scope::File, &[NVS],
        "static void ${1:nvs_init}(void) {\n\tesp_err_t err = nvs_flash_init();\n\
         \tif (err == ESP_ERR_NVS_NO_FREE_PAGES || err == ESP_ERR_NVS_NEW_VERSION_FOUND) {\n\
         \t\tESP_ERROR_CHECK(nvs_flash_erase());\n\t\terr = nvs_flash_init();\n\t}\n\tESP_ERROR_CHECK(err);$0\n}",
    ),
    snippet(
        "nvs", Scope::Function, &[NVS, "\"nvs.h\""],
        "nvs_handle_t ${1:nvs};\nESP_ERROR_CHECK(nvs_open(\"${2:storage}\", NVS_READWRITE, &$1));\n\
         ESP_ERROR_CHECK(nvs_set_i32($1, \"${3:key}\", ${4:0}));\nESP_ERROR_CHECK(nvs_commit($1));\nnvs_close($1);$0",
    ),
    snippet(
        "wifi", Scope::File, &["<string.h>", "\"esp_event.h\"", "\"esp_netif.h\"", "\"esp_wifi.h\""],
        "static void wifi_event_handler(void *arg, esp_event_base_t base, int32_t id, void *data) {\n\
         \tif (base == WIFI_EVENT && (id == WIFI_EVENT_STA_START || id == WIFI_EVENT_STA_DISCONNECTED)) {\n\
         \t\tesp_wifi_connect();\n\t}\n\
         \tif (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {\n\t\t// Connected to the network.\n\t\t$0\n\t}\n}\n\n\
         // Initialize NVS first: Wi-Fi keeps its data there.\n\
         static void ${3:wifi_start}(void) {\n\
         \tESP_ERROR_CHECK(esp_netif_init());\n\tESP_ERROR_CHECK(esp_event_loop_create_default());\n\
         \tesp_netif_create_default_wifi_sta();\n\n\
         \tconst wifi_init_config_t init_config = WIFI_INIT_CONFIG_DEFAULT();\n\
         \tESP_ERROR_CHECK(esp_wifi_init(&init_config));\n\
         \tESP_ERROR_CHECK(esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID, wifi_event_handler, NULL));\n\
         \tESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, wifi_event_handler, NULL));\n\n\
         \twifi_config_t wifi_config = {};\n\
         \tstrlcpy((char *)wifi_config.sta.ssid, \"${1:ssid}\", sizeof(wifi_config.sta.ssid));\n\
         \tstrlcpy((char *)wifi_config.sta.password, \"${2:password}\", sizeof(wifi_config.sta.password));\n\
         \tESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_STA));\n\
         \tESP_ERROR_CHECK(esp_wifi_set_config(WIFI_IF_STA, &wifi_config));\n\
         \tESP_ERROR_CHECK(esp_wifi_start());\n}",
    ),
];

/// Templates for ESP8266_RTOS_SDK, which has older drivers, in place of those with the same shortcut from [`ALL`].
const ESP8266: &[Snippet] = &[
    snippet(
        "i2c", Scope::File, &["\"driver/i2c.h\""],
        "static void ${1:sensor_init}(void) {\n\
         \ti2c_config_t config = {};\n\tconfig.mode = I2C_MODE_MASTER;\n\
         \tconfig.sda_io_num = ${2:GPIO_NUM_4};\n\tconfig.sda_pullup_en = GPIO_PULLUP_ENABLE;\n\
         \tconfig.scl_io_num = ${3:GPIO_NUM_5};\n\tconfig.scl_pullup_en = GPIO_PULLUP_ENABLE;\n\
         \tconfig.clk_stretch_tick = 300;\n\
         \tESP_ERROR_CHECK(i2c_driver_install(I2C_NUM_0, config.mode));\n\
         \tESP_ERROR_CHECK(i2c_param_config(I2C_NUM_0, &config));$0\n}",
    ),
    snippet(
        "i2c", Scope::Function, &["\"driver/i2c.h\"", TASK],
        "// Write the register address, then read its value.\n\
         const uint8_t ${1:reg} = ${2:0x00};\nuint8_t ${3:data}[${4:1}];\n\
         i2c_cmd_handle_t ${5:cmd} = i2c_cmd_link_create();\n\
         i2c_master_start($5);\n\
         i2c_master_write_byte($5, (${6:0x3C} << 1) | I2C_MASTER_WRITE, true);\n\
         i2c_master_write_byte($5, $1, true);\n\
         i2c_master_start($5);\n\
         i2c_master_write_byte($5, ($6 << 1) | I2C_MASTER_READ, true);\n\
         i2c_master_read($5, $3, sizeof($3), I2C_MASTER_LAST_NACK);\n\
         i2c_master_stop($5);\n\
         ESP_ERROR_CHECK(i2c_master_cmd_begin(I2C_NUM_0, $5, pdMS_TO_TICKS(100)));\n\
         i2c_cmd_link_delete($5);$0",
    ),
    snippet(
        "wifi", Scope::File, &["<string.h>", "\"esp_event.h\"", "\"esp_netif.h\"", "\"esp_wifi.h\""],
        "static void wifi_event_handler(void *arg, esp_event_base_t base, int32_t id, void *data) {\n\
         \tif (base == WIFI_EVENT && (id == WIFI_EVENT_STA_START || id == WIFI_EVENT_STA_DISCONNECTED)) {\n\
         \t\tesp_wifi_connect();\n\t}\n\
         \tif (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {\n\t\t// Connected to the network.\n\t\t$0\n\t}\n}\n\n\
         // Initialize NVS first: Wi-Fi keeps its data there.\n\
         static void ${3:wifi_start}(void) {\n\
         \tESP_ERROR_CHECK(esp_netif_init());\n\tESP_ERROR_CHECK(esp_event_loop_create_default());\n\n\
         \tconst wifi_init_config_t init_config = WIFI_INIT_CONFIG_DEFAULT();\n\
         \tESP_ERROR_CHECK(esp_wifi_init(&init_config));\n\
         \tESP_ERROR_CHECK(esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID, wifi_event_handler, NULL));\n\
         \tESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, wifi_event_handler, NULL));\n\n\
         \twifi_config_t wifi_config = {};\n\
         \tstrlcpy((char *)wifi_config.sta.ssid, \"${1:ssid}\", sizeof(wifi_config.sta.ssid));\n\
         \tstrlcpy((char *)wifi_config.sta.password, \"${2:password}\", sizeof(wifi_config.sta.password));\n\
         \tESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_STA));\n\
         \tESP_ERROR_CHECK(esp_wifi_set_config(ESP_IF_WIFI_STA, &wifi_config));\n\
         \tESP_ERROR_CHECK(esp_wifi_start());\n}",
    ),
];

const AVR_IO: &str = "<avr/io.h>";

/// Templates for AVR chips, only with names that all of them have. They stand next to those from [`ALL`] that use the C language alone.
const AVR: &[Snippet] = &[
    snippet("delay", Scope::Function, &["<util/delay.h>"], "_delay_ms(${1:1000});$0"),
    snippet("output", Scope::Function, &[AVR_IO], "DDR${1:B} |= _BV(${2:PB0});\nPORT$1 |= _BV($2);$0"),
    snippet(
        "input", Scope::Function, &[AVR_IO],
        "// An input with a pull-up resistor: it reads 0 when connected to GND.\n\
         DDR${1:B} &= ~_BV(${2:PB0});\nPORT$1 |= _BV($2);\nif (!(PIN$1 & _BV($2))) {\n\t$0\n}",
    ),
    snippet(
        "isr", Scope::File, &["<avr/interrupt.h>"],
        "// Runs in an interrupt: keep it short. Variables shared with the program must be `volatile`.\nISR(${1:INT0_vect}) {\n\t$0\n}",
    ),
    snippet("isr", Scope::Function, &["<avr/interrupt.h>"], "// Interrupts also need to be enabled in the registers of their source.\nsei();$0"),
    snippet("eeprom", Scope::File, &["<avr/eeprom.h>"], "static uint8_t EEMEM ${1:saved} = ${2:0};$0"),
    snippet(
        "eeprom", Scope::Function, &["<avr/eeprom.h>"],
        "uint8_t ${1:value} = eeprom_read_byte(&${2:saved});\neeprom_update_byte(&$2, $1 + 1);$0",
    ),
    snippet("progmem", Scope::File, &["<avr/pgmspace.h>"], "// Kept in flash and not in RAM. Read it with pgm_read_byte().\nstatic const char ${1:text}[] PROGMEM = \"${2:text}\";$0"),
    snippet("watchdog", Scope::Function, &["<avr/wdt.h>"], "// Restarts the chip when wdt_reset() is not called in time.\nwdt_enable(${1:WDTO_2S});$0"),
];

/// All templates of the family in the order of the list.
fn family_templates(family: Family) -> impl Iterator<Item = &'static Snippet> {
    let own = if family == Family::Esp8266 { ESP8266 } else { &[] };
    let avr = family == Family::Avr;
    let common = ALL.iter().filter(move |s| !avr || s.headers.is_empty());
    let common = common.map(move |s| own.iter().find(|o| o.key == s.key && o.scope == s.scope).unwrap_or(s));
    common.chain(if avr { AVR } else { &[] })
}

/// Templates that can be inserted in place of the word ending at `at`: its beginning and the list. The word must be the first one in the
/// line, so that Tab does not replace ordinary names, e.g. the variable `timer` in an expression.
pub fn available(text: &str, lang: Lang, at: usize, family: Family) -> Option<(usize, Vec<&'static Snippet>)> {
    let start = word_start(text, lang, at)?;
    let scope = code::scope(text, lang, start)?;
    Some((start, family_templates(family).filter(|s| s.scope == scope).collect()))
}

/// The template whose shortcut stands before `at`.
pub fn typed(text: &str, lang: Lang, at: usize, family: Family) -> Option<(usize, &'static Snippet)> {
    let word = &text[word_start(text, lang, at)?..at];
    // Without this check every Tab would split the whole file into fragments.
    if !ALL.iter().chain(AVR).any(|s| s.key == word) || text[at..].bytes().next().is_some_and(highlight::is_ident) {
        return None;
    }
    let (start, list) = available(text, lang, at, family)?;
    list.into_iter().find(|s| s.key == word).map(|s| (start, s))
}

fn word_start(text: &str, lang: Lang, at: usize) -> Option<usize> {
    let before = text.get(..at).filter(|_| lang == Lang::C)?;
    let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
    let word = line.trim_start();
    word.bytes().all(highlight::is_ident).then(|| at - word.len())
}

/// A place to fill in and its number; 0 is the final cursor place.
#[derive(Clone, Debug, PartialEq)]
struct Stop {
    number: u8,
    range: Range<usize>,
}

impl Snippet {
    /// The description in the suggestion list.
    pub fn title(&self) -> &'static str {
        match (self.key, self.scope) {
            ("for" | "while" | "do", _) => tr!("snippets.loop"),
            ("if", _) => tr!("snippets.if"),
            ("switch", _) => tr!("snippets.switch"),
            ("struct", _) => tr!("snippets.struct"),
            ("enum", _) => tr!("snippets.enum"),
            ("log", Scope::File) => tr!("snippets.log_tag"),
            ("log", _) => tr!("snippets.log"),
            ("delay", _) => tr!("snippets.delay"),
            ("task", Scope::File) => tr!("snippets.task"),
            ("task", _) => tr!("snippets.task_start"),
            ("timer", Scope::File) => tr!("snippets.timer"),
            ("timer", _) => tr!("snippets.timer_start"),
            // The ESP form registers the function of a pin, and in AVR any interrupt can be used.
            ("isr", Scope::File) if AVR.contains(self) => tr!("snippets.avr_isr"),
            ("isr", _) if AVR.contains(self) => tr!("snippets.avr_isr_start"),
            ("isr", Scope::File) => tr!("snippets.isr"),
            ("isr", _) => tr!("snippets.isr_start"),
            ("i2c", Scope::File) => tr!("snippets.i2c"),
            ("i2c", _) => tr!("snippets.i2c_read"),
            ("nvs", Scope::File) => tr!("snippets.nvs"),
            ("nvs", _) => tr!("snippets.nvs_write"),
            ("wifi", _) => tr!("snippets.wifi"),
            ("output", _) => tr!("snippets.output"),
            ("input", _) => tr!("snippets.input"),
            ("eeprom", Scope::File) => tr!("snippets.eeprom"),
            ("eeprom", _) => tr!("snippets.eeprom_use"),
            ("progmem", _) => tr!("snippets.progmem"),
            ("watchdog", _) => tr!("snippets.watchdog"),
            _ => "",
        }
    }

    /// The content in the style `style`, with the indentation `indent` from the second line on.
    fn render(&self, style: &CodeStyle, indent: &str) -> (String, Vec<Stop>) {
        let unit = style.unit();
        let mut body = self.body.replace('^', if style.indent_case { "\t" } else { "" });
        if !style.space_before_paren {
            for word in ["for", "while", "if", "switch"] {
                body = body.replace(&format!("{word} ("), &format!("{word}("));
            }
        }
        if style.pointer_left {
            body = body.replace("void *", "void* ").replace("char *TAG", "char* TAG").replace("(char *)", "(char*)");
        }
        let (mut out, mut stops) = (String::new(), vec![]);
        let mut defaults: Vec<(u8, &str)> = vec![];
        for (n, line) in body.split('\n').enumerate() {
            if n > 0 {
                out.push('\n');
            }
            let tabs = line.len() - line.trim_start_matches('\t').len();
            let start = if n > 0 && !line.is_empty() { indent.to_owned() } else { String::new() } + &unit.repeat(tabs);
            out.push_str(&start);
            let code = out.len();
            let mut rest = &line[tabs..];
            while let Some(i) = rest.find('$') {
                out.push_str(&rest[..i]);
                rest = &rest[i + 1..];
                let (number, text, len) = match rest.strip_prefix('{') {
                    Some(r) => {
                        let end = r.find('}').expect("a closed template place");
                        defaults.push((r.as_bytes()[0] - b'0', &r[2..end]));
                        (r.as_bytes()[0] - b'0', &r[2..end], end + 2)
                    }
                    None => {
                        let number = rest.as_bytes()[0] - b'0';
                        (number, defaults.iter().find(|d| d.0 == number).map_or("", |d| d.1), 1)
                    }
                };
                stops.push(Stop { number, range: out.len()..out.len() + text.len() });
                out.push_str(text);
                rest = &rest[len..];
            }
            out.push_str(rest);
            if let Some(head) = out[code..].strip_suffix(" {").filter(|h| style.brace_below(h)) {
                out.truncate(code + head.len());
                out.push_str(&format!("\n{}{}{{", if n > 0 { "" } else { indent }, start));
            }
        }
        (out, stops)
    }

    /// Inserts a template in place of `range` and adds the missing headers. Returns the selection and the places to fill in.
    pub fn insert(&self, text: &mut String, range: Range<usize>, style: &CodeStyle) -> (Range<usize>, Option<Session>) {
        let Range { mut start, mut end } = range;
        for header in self.headers.iter().filter(|h| !crate::symbols::has_include(text, h)).collect::<Vec<_>>() {
            let (at, new) = crate::symbols::include_edit(text, header);
            text.insert_str(at, &new);
            if at <= start {
                start += new.len();
                end += new.len();
            }
        }
        let line = &text[text[..start].rfind('\n').map_or(0, |i| i + 1)..start];
        let indent = line[..line.len() - line.trim_start().len()].to_owned();
        let (body, mut stops) = self.render(style, &indent);
        text.replace_range(start..end, &body);
        for s in &mut stops {
            s.range = s.range.start + start..s.range.end + start;
        }
        let mut session = Session { text: text.clone(), stops, current: 0 };
        match session.go(true) {
            Some(first) if session.stops[session.current].number != 0 => (first, Some(session)),
            last => (last.unwrap_or(start + body.len()..start + body.len()), None),
        }
    }
}

/// Filling in an inserted template.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// The text that contains the places.
    text: String,
    /// The places in text order.
    stops: Vec<Stop>,
    current: usize,
}

impl Session {
    /// The next or previous place. Right after a template is inserted the next one is the first.
    fn go(&mut self, first: bool) -> Option<Range<usize>> {
        let now = if first { 0 } else { self.stops.get(self.current)?.number };
        let next = self.stops.iter().map(|s| s.number).filter(|n| *n > now).min().unwrap_or(0);
        self.select(next)
    }

    fn select(&mut self, number: u8) -> Option<Range<usize>> {
        self.current = self.stops.iter().position(|s| s.number == number)?;
        Some(self.stops[self.current].range.clone())
    }

    /// Goes to the next place; `true` means that it was the last one.
    pub fn advance(&mut self) -> Option<(Range<usize>, bool)> {
        let range = self.go(false)?;
        Some((range, self.stops[self.current].number == 0))
    }

    /// Returns to the previous place; stays in the first one.
    pub fn previous(&mut self) -> Option<Range<usize>> {
        let now = self.stops.get(self.current)?.number;
        let number = self.stops.iter().map(|s| s.number).filter(|n| (1..now).contains(n)).max().unwrap_or(now);
        self.select(number)
    }

    /// Whether the text has not changed since the last synchronization.
    pub fn is_current(&self, text: &str) -> bool {
        self.text == text
    }

    /// The places to fill in and whether they have the same text as the current one.
    pub fn places(&self) -> impl Iterator<Item = (&Range<usize>, bool)> {
        let now = self.stops[self.current].number;
        self.stops.iter().filter(|s| s.number != 0).map(move |s| (&s.range, s.number == now))
    }

    /// After a text change copies the current place to its repetitions and returns the shift of the selection `selection`.
    /// `None` ends filling in: the change is outside the current place or the cursor has left it.
    pub fn sync(&mut self, text: &mut String, selection: &Range<usize>) -> Option<isize> {
        let mut moved = 0;
        if *text != self.text {
            let Stop { number, range } = self.stops.get(self.current)?.clone();
            let tail = self.text.len() - range.end;
            let same = text.len() >= range.start + tail
                && text.as_bytes()[..range.start] == self.text.as_bytes()[..range.start]
                && text.as_bytes()[text.len() - tail..] == self.text.as_bytes()[range.end..];
            if !same {
                return None;
            }
            let new = text[range.start..text.len() - tail].to_owned();
            let mut shift = 0;
            for (i, s) in self.stops.iter_mut().enumerate() {
                let (start, len) = (s.range.start.checked_add_signed(shift)?, s.range.len());
                let mut size = len;
                if s.number == number {
                    size = new.len();
                    if i == self.current {
                        moved = shift;
                    } else {
                        text.replace_range(start..start + len, &new);
                    }
                    shift += size as isize - len as isize;
                }
                s.range = start..start + size;
            }
            self.text.clone_from(text);
        }
        let sel = selection.start.checked_add_signed(moved)?..selection.end.checked_add_signed(moved)?;
        let inside = |s: &Stop| s.number != 0 && s.range.start <= sel.start && sel.end <= s.range.end;
        if !inside(&self.stops[self.current]) {
            self.current = self.stops.iter().position(inside)?;
        }
        Some(moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(key: &str, scope: Scope) -> &'static Snippet {
        ALL.iter().find(|s| s.key == key && s.scope == scope).unwrap()
    }

    /// Expands the shortcut before `|`.
    fn expand(marked: &str, style: &CodeStyle) -> (String, Range<usize>, Option<Session>) {
        let at = marked.find('|').unwrap();
        let mut text = marked.replacen('|', "", 1);
        let (start, s) = typed(&text, Lang::C, at, Family::Esp32).unwrap();
        let (sel, session) = s.insert(&mut text, start..at, style);
        (text, sel, session)
    }

    #[test]
    fn every_template_is_complete() {
        assert!(ESP8266.iter().all(|s| ALL.iter().any(|a| (a.key, a.scope) == (s.key, s.scope))));
        for (list, i, s) in [ALL, ESP8266].into_iter().flat_map(|l| l.iter().enumerate().map(move |(i, s)| (l, i, s))) {
            assert!(!s.title().is_empty() && !s.title().starts_with("snippets."), "{}", s.key);
            assert!(list[..i].iter().all(|o| (o.key, o.scope) != (s.key, s.scope)), "{}", s.key);
            let (text, stops) = s.render(&CodeStyle::default(), "");
            assert!(!text.contains(['$', '^', '\t']), "{text}");
            assert_eq!(stops.iter().filter(|s| s.number == 0).count(), 1, "{}", s.key);
            // Every repetition has the text of its place.
            for a in &stops {
                let first = stops.iter().find(|b| b.number == a.number).unwrap();
                assert_eq!(text[a.range.clone()], text[first.range.clone()], "{}", s.key);
                assert_eq!(a.range.is_empty(), a.number == 0, "{}", s.key);
            }
            assert_eq!(code::bracket_pairs(&text, Lang::C).len(), text.matches(['(', ')', '[', ']', '{', '}']).count(), "{text}");
            assert!(text.lines().all(|l| l.len() <= 120 && l.trim_end() == l || l.trim().is_empty()), "{text}");
        }
    }

    #[test]
    fn shortcut_works_only_at_the_start_of_a_statement() {
        let key = |marked: &str| {
            let at = marked.find('|').unwrap();
            typed(&marked.replacen('|', "", 1), Lang::C, at, Family::Esp32).map(|(_, s)| (s.key, s.scope))
        };
        assert_eq!(key("task|"), Some(("task", Scope::File)));
        assert_eq!(key("void f(void)\n{\n    task|\n}\n"), Some(("task", Scope::Function)));
        assert_eq!(key("extern \"C\" {\ntask|\n}"), Some(("task", Scope::File)));
        for t in ["for|", "x = task|", "void f() { g(\n    timer|); }", "// a\n/* b\ntask| */", "task|s", "tas|", "|", "enum {\n    timer|\n}", "żtask|"] {
            assert_eq!(key(t), None, "{t}");
        }
        assert!(typed("task", Lang::Python, 4, Family::Esp32).is_none());
    }

    #[test]
    fn body_follows_code_style() {
        let main = "void f(void)\n{\n\tfor|\n}\n";
        let (text, sel, _) = expand(main, &CodeStyle::default());
        assert_eq!(text, "void f(void)\n{\n\tfor (int i = 0; i < count; i++) {\n\t    \n\t}\n}\n");
        assert_eq!(&text[sel], "i");
        let style = CodeStyle { brace_control: true, tabs: true, space_before_paren: false, indent_case: true, pointer_left: true, ..Default::default() };
        assert_eq!(expand(main, &style).0, "void f(void)\n{\n\tfor(int i = 0; i < count; i++)\n\t{\n\t\t\n\t}\n}\n");
        assert!(expand("void f(void)\n{\n\tswitch|\n}\n", &style).0.contains("\n\t{\n\t\tcase 0:\n\t\t\t\n\t\t\tbreak;\n\t\tdefault:"));
        let task = expand("task|\n", &style).0;
        assert!(task.contains("\nstatic void my_task(void* arg)\n{\n\twhile(1)\n\t{\n"), "{task}");
    }

    #[test]
    fn missing_headers_are_added() {
        let (text, sel, _) = expand("#include \"nvs_flash.h\"\n\ntask|\n", &CodeStyle::default());
        assert!(text.starts_with("#include \"nvs_flash.h\"\n#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\n\nstatic void my_task"), "{text}");
        assert_eq!(&text[sel], "my_task");
        let (text, ..) = expand("task|", &CodeStyle::default());
        assert_eq!(text.matches("#include").count(), 2);
        assert_eq!(expand(&format!("{text}\ntask|"), &CodeStyle::default()).0.matches("#include").count(), 2);
    }

    #[test]
    fn repeated_places_change_together() {
        let (mut text, sel, session) = expand("void f(void)\n{\n    for|\n}\n", &CodeStyle::default());
        let mut s = session.unwrap();
        // A second letter the same as the text after the place must not mislead the comparison.
        text.replace_range(sel.clone(), "row ");
        assert_eq!(s.sync(&mut text, &(sel.start + 4..sel.start + 4)), Some(0));
        assert!(text.contains("for (int row  = 0; row  < count; row ++)"), "{text}");
        let (count, last) = s.advance().unwrap();
        assert_eq!((&text[count.clone()], last), ("count", false));
        assert_eq!(&text[s.previous().unwrap()], "row ");

        // A change in a repetition also corrects earlier places and moves the cursor.
        let third = text.rfind("row ").unwrap();
        assert_eq!(s.sync(&mut text, &(third..third)), Some(0));
        text.replace_range(third..third + 4, "x");
        assert_eq!(s.sync(&mut text, &(third + 1..third + 1)), Some(-6));
        assert!(text.contains("for (int x = 0; x < count; x++)"), "{text}");

        assert_eq!(&text[s.advance().unwrap().0], "count");
        let (end, last) = s.advance().unwrap();
        assert!(last && end.is_empty());
        // A change in another place or the cursor leaving ends filling in.
        assert_eq!(s.clone().sync(&mut text, &(0..0)), None);
        text.insert(0, ' ');
        assert_eq!(s.sync(&mut text, &(1..1)), None);
    }

    #[test]
    fn templates_have_both_forms() {
        for key in ["task", "timer", "isr", "i2c", "nvs", "log"] {
            find(key, Scope::File);
            find(key, Scope::Function);
        }
    }
}
