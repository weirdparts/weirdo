export async function controller() {
  if (!('serviceWorker' in navigator))
    throw Error('Use HTTPS and enable service workers to load the compiler.')
  if (!navigator.serviceWorker.controller)
    await new Promise<void>((resolve, reject) => {
      const finish = () => {
        clearTimeout(timer)
        navigator.serviceWorker.removeEventListener('controllerchange', finish)
        if (navigator.serviceWorker.controller) resolve()
        else reject(Error('Reload to install the compiler service worker.'))
      }
      const timer = setTimeout(finish, 15000)
      navigator.serviceWorker.addEventListener('controllerchange', finish)
    })
  return navigator.serviceWorker.controller!
}
export async function packs(action: 'install' | 'status') {
  const worker = await controller()
  const { port1, port2 } = new MessageChannel()
  return new Promise<boolean>((resolve) => {
    const timeout = setTimeout(() => {
      port1.close()
      resolve(false)
    }, 180000)
    port1.onmessage = (e) => {
      clearTimeout(timeout)
      port1.close()
      resolve(e.data === true)
    }
    worker.postMessage(action, [port2])
  })
}
