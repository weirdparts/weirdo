export type Port = [path: string, product: string, serial: string, vid: number, pid: number]
export function validUpload(
  [, name, , vid, pid]: Port,
  target: string,
  usb?: { product?: string; vid: number; pid: number } | null,
) {
  if (target === 'd121')
    return (
      !(vid === 0x16d0 && [0x1600, 0x1601, 0x1602].includes(pid)) &&
      !['Logica', 'Diretta', 'Diretta Boot', 'Aria'].includes(name)
    )
  if (target === 'diretta')
    return (
      ((vid === 0x1209 && pid === 1) || (vid === 0x16d0 && pid === 0x1601)) &&
      (name === 'Diretta' || name === 'Diretta Boot')
    )
  return !!usb && vid === usb.vid && pid === usb.pid && (!usb.product || usb.product === name)
}
export function reconnect(before: Port, ports: Port[]) {
  const [path, product, serial, vid, pid] = before
  const matches = ports.filter(
    (p) =>
      p[1] === (product === 'Diretta Boot' ? 'Diretta' : product) &&
      ((p[3] === vid && p[4] === pid) ||
        (product === 'Diretta' &&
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
