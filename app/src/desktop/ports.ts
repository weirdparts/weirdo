export type Port = [path: string, product: string, serial: string, vid: number, pid: number]
/** The USB product name. Older firmware capitalizes it. */
export const productOf = (port: Port) => port[1].toLowerCase()
export function validUpload(
  port: Port,
  target: string,
  usb?: { product?: string; vid: number; pid: number } | null,
) {
  const [, , , vid, pid] = port
  const name = productOf(port)
  if (target === 'd121')
    return (
      !(vid === 0x16d0 && [0x1600, 0x1601, 0x1602].includes(pid)) &&
      !['logica', 'diretta', 'diretta boot', 'aria'].includes(name)
    )
  if (target === 'diretta')
    return (
      ((vid === 0x1209 && pid === 1) || (vid === 0x16d0 && pid === 0x1601)) &&
      (name === 'diretta' || name === 'diretta boot')
    )
  return (
    !!usb &&
    vid === usb.vid &&
    pid === usb.pid &&
    (!usb.product || usb.product.toLowerCase() === name)
  )
}
export function reconnect(before: Port, ports: Port[]) {
  const [path, , serial, vid, pid] = before
  const product = productOf(before)
  const matches = ports.filter(
    (p) =>
      productOf(p) === (product === 'diretta boot' ? 'diretta' : product) &&
      ((p[3] === vid && p[4] === pid) ||
        (product === 'diretta' &&
          vid === 0x1209 &&
          pid === 1 &&
          p[3] === 0x16d0 &&
          p[4] === 0x1601)),
  )
  if (serial) {
    const same = matches.filter((p) => p[2] === serial)
    return same.length === 1 ? same[0] : undefined
  }
  return matches.find((p) => p[0] === path)
}
