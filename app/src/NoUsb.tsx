import { useState } from 'react'
import type { Build } from './build'
import type { Target } from './boards'
import { Confirm } from './Dialog'
import { usbWarning } from './usePreference'

/** Whether to ask before saving this program. */
export const warnsNoUsb = (build: Build) =>
  !!build.silent && !build.ram && localStorage.getItem('weirdo:' + usbWarning) !== 'false'

export default function NoUsb({
  target,
  run,
  close,
}: {
  target: Target
  run: () => void
  close: () => void
}) {
  const [hide, setHide] = useState(false)
  return (
    <Confirm
      title="This program has no USB"
      action="Flash anyway"
      close={close}
      run={() => {
        if (hide) localStorage.setItem('weirdo:' + usbWarning, 'false')
        run()
      }}
    >
      <p>
        The board will leave the serial port list while it runs, so the IDE can’t restart it for the
        next upload.
      </p>
      <p>
        {target === 'diretta'
          ? 'To upload again, double-tap RESET. If the USB loader was erased, you need an SWD programmer.'
          : 'To upload again, hold BOOT while plugging in. A board without a BOOT button needs an SWD programmer.'}
      </p>
      <label className="check">
        <input type="checkbox" checked={hide} onChange={(e) => setHide(e.target.checked)} />
        Don’t remind me again
      </label>
    </Confirm>
  )
}
