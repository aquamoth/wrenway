// The household Wi-Fi as a QR code a phone's camera joins: its text in the WIFI: format, and the code
// drawn as one SVG path. Plain functions with no DOM, so the tests can work out the same code.
import qrcode from 'qrcode-generator'

/**
 * The text of a QR code that joins the Wi-Fi `name` with `password`, in the WIFI: format phones'
 * cameras read: `WIFI:T:WPA;S:name;P:password;;`, with `\`, `;`, `,`, `:` and `"` escaped by a
 * backslash. WPA, since the access points are set up by hand with a password.
 */
export function wifiText(name: string, password: string): string {
  return `WIFI:T:WPA;S:${escape(name)};P:${escape(password)};;`
}

const escape = (value: string) => value.replace(/[\\;,:"]/g, (c) => `\\${c}`)

/**
 * A QR code of `text`: how many modules wide it is, and one SVG path of its dark modules, one unit
 * each. The text goes in as UTF-8, as phones read it, so a name with letters beyond ASCII joins too.
 */
export function qrCode(text: string): { size: number; path: string } {
  const qr = qrcode(0, 'M')
  // The library takes one byte per character: hand it the UTF-8 bytes that way.
  qr.addData(String.fromCharCode(...new TextEncoder().encode(text)), 'Byte')
  qr.make()
  const size = qr.getModuleCount()
  let path = ''
  for (let row = 0; row < size; row++) {
    for (let column = 0; column < size; column++) {
      if (qr.isDark(row, column)) path += `M${column} ${row}h1v1h-1z`
    }
  }
  return { size, path }
}
