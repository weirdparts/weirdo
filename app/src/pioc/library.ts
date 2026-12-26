/** The ready-made programs, each with a sketch that uses it. */
const files = import.meta.glob('../../../crates/weird-pioc-programs/programs/*.{rs,cpp}', {
  query: '?raw',
  import: 'default',
  eager: true,
}) as Record<string, string>

const about = [
  ['wave', 'Square Wave', 'A square wave on both pins'],
  ['leds', 'LED Strip', 'A light that runs along WS2812 LEDs'],
  ['uart', 'Serial Port', 'Another UART, with a queue each way'],
  ['encoder', 'Rotary Encoder', 'Counts every step, however busy the sketch is'],
  ['dht22', 'DHT22', 'A temperature and humidity sensor'],
  ['hx711', 'HX711', 'The amplifier of a load cell'],
  ['dshot', 'DShot', 'A brushless motor controller'],
]

export const programs = about.map(([file, name, summary]) => {
  const text = (end: string) =>
    files[`../../../crates/weird-pioc-programs/programs/${file}.${end}`] ?? ''
  return { name, summary, path: `src/${file}.rs`, text: text('rs'), sketch: text('cpp') }
})
