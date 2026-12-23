import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { command, menuActions } from './bridge'

type Props = { disabled: boolean } & (
  { welcome: () => void } | { installing: (busy: boolean) => void }
)

export default function Updates(props: Props) {
  const [manual, setManual] = useState(false)
  const [installing, setInstalling] = useState(false)
  const [error, setError] = useState(false)
  const update = useQuery({
    queryKey: ['desktop-update'],
    queryFn: () => command<string | null>('check_update'),
    staleTime: 6 * 60 * 60 * 1000,
    refetchInterval: 6 * 60 * 60 * 1000,
    refetchOnWindowFocus: false,
    retry: false,
    networkMode: 'always',
    enabled: !installing,
  })
  function check() {
    if (installing) return
    setManual(true)
    setError(false)
    void update.refetch()
  }
  useEffect(() =>
    menuActions((name) => {
      if (name === 'updates') check()
    }),
  )

  async function install() {
    if (!('installing' in props) || !update.data || props.disabled || installing) return
    setInstalling(true)
    props.installing(true)
    try {
      await command('install_update', { version: update.data })
    } catch {
      setInstalling(false)
      props.installing(false)
      setError(true)
    }
  }

  if (installing) return <span role="status">Installing {update.data} and restarting…</span>
  if (manual && update.isFetching) return <span role="status">Checking for updates…</span>
  if (error || (manual && update.isError))
    return (
      <button onClick={check}>
        {error ? 'Update failed' : 'Couldn’t check for updates'} · Try again
      </button>
    )
  if (update.data)
    return 'welcome' in props ? (
      <button
        disabled={props.disabled}
        onClick={props.welcome}
        title="Review the update on Welcome"
      >
        Update to {update.data}…
      </button>
    ) : (
      <button disabled={props.disabled} onClick={install}>
        Install {update.data} and restart
      </button>
    )
  if (manual) return <button onClick={() => setManual(false)}>Up to date · Dismiss</button>
  return null
}
