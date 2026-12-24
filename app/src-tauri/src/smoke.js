// Runs only when WEIRDWARE_SMOKE is set on a debug host. Never touches a device.
;(async () => {
  const send = (message) => window.__TAURI_INTERNALS__.invoke('smoke_report', { message })
  const wait = async (fn) => {
    for (let i = 0; i < 4500; i++) {
      const result = fn()
      if (result) return result
      await new Promise((r) => setTimeout(r, 200))
    }
    throw Error('Timed out waiting for ' + fn)
  }
  try {
    await send('Webview started')
    const el = (s) => document.querySelector(s)
    const button = (label) =>
      [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === label)
    addEventListener('error', (e) => send('error ' + e.message))
    addEventListener('unhandledrejection', (e) => send('error ' + e.reason))
    const card = await wait(() => el('[aria-label="Diretta Rust"]'))
    if (document.querySelectorAll('.starters button').length !== 7)
      throw Error('Expected all seven Chiare and Diretta starters')
    const guides = document.querySelectorAll('a[href^="https://docs.weirdware.net/"]')
    if (guides.length < 4) throw Error('Missing documentation links')
    for (const link of guides) {
      const click = new MouseEvent('click', { bubbles: true, cancelable: true })
      if (link.dispatchEvent(click)) throw Error('Guide did not use the system browser bridge')
    }
    const mode = el('.color-mode select')
    if (
      !mode ||
      parseFloat(getComputedStyle(mode).paddingLeft) < 30 ||
      getComputedStyle(mode).appearance !== 'none'
    )
      throw Error('Theme selector overlaps the icon')
    await send('Guide clicks and theme selector checked')
    card.click()
    await wait(() => el('.view-lines') || el('[role=alert]'))
    if (!el('.view-lines')) throw Error(el('[role=alert]').innerText)
    await send('Monaco ready')
    button('Terminal').click()
    await wait(() => el('.terminal-host canvas'))
    await send('Terminal mounted')
    el('[aria-label="Assistant (MCP)"]').click()
    const pair = await wait(() => button('Pair assistant'))
    pair.click()
    const copy = await wait(() => button('Copy MCP configuration'))
    let config
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        write: async () => {},
        writeText: async (text) => {
          config = JSON.parse(text)
        },
      },
    })
    copy.click()
    await wait(() => config)
    await send('pair ' + config.mcpServers.weirdo.env.WEIRDO_PAIR)
    await send('Local MCP read and scope checks passed')
    const id = location.pathname.split('/').pop()
    const git = (operation, value = '') =>
      window.__TAURI_INTERNALS__.invoke('git_action', { id, operation, value })
    await git('init')
    await git('stage', 'src/main.rs')
    if (!(await git('staged', 'src/main.rs')).includes('src/main.rs'))
      throw Error('Missing staged source')
    await git('unstage', 'src/main.rs')
    await send('Git staged and unstaged starter')
    button('Build').click()
    await wait(() => el('.output')?.innerText.match(/Verified |Build stopped/))
    await send(
      el('.output').innerText.includes('Verified ')
        ? 'PASS'
        : 'FAIL ' + el('.output').innerText.slice(-250),
    )
  } catch (e) {
    await send('FAIL ' + e)
  }
})()
