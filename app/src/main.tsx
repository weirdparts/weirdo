import type { ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import {
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
  redirect,
  Link,
} from '@tanstack/react-router'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ColorModeProvider } from './ColorMode'
import Welcome from './Welcome'
import { available } from './boards'
import { createStarter, load } from './workspace'
import Studio from './Studio'
import { notify, Toasts } from './toasts'
import './style.css'

function Message({ title, children }: { title: string; children: ReactNode }) {
  return (
    <main className="message-page">
      <strong className="brand">Weirdo</strong>
      <h1>{title}</h1>
      <p role="alert">{children}</p>
      <Link to="/" className="tool primary">
        Open projects
      </Link>
    </main>
  )
}
const root = createRootRoute({
  errorComponent: ({ error }) => (
    <Message title="Could not open this project">
      {error instanceof Error ? error.message : String(error)}
    </Message>
  ),
  notFoundComponent: () => (
    <Message title="Page not found">Check the address, or open one of your projects.</Message>
  ),
})
const index = createRoute({
  getParentRoute: () => root,
  path: '/',
  component: Welcome,
})
const example = createRoute({
  getParentRoute: () => root,
  path: '/new/$board/$runtime',
  beforeLoad: async ({ params: { board, runtime: name } }) => {
    if (board !== 'chiare' && board !== 'diretta') throw Error('Unsupported board')
    const runtime = available(board).find((x) => x === name)
    if (!runtime) throw Error('Unsupported runtime')
    const ws = await createStarter(board, runtime)
    throw redirect({ to: '/w/$id', params: { id: ws.id }, replace: true })
  },
})
const workspace = createRoute({
  getParentRoute: () => root,
  path: '/w/$id',
  loader: ({ params }) => load(params.id),
  component: () => {
    const ws = workspace.useLoaderData()
    return <Studio key={ws.id} initial={ws} />
  },
})
const router = createRouter({
  routeTree: root.addChildren([index, example, workspace]),
  defaultGcTime: 0,
  defaultPendingComponent: () => (
    <main className="message-page" role="status">
      Opening project…
    </main>
  ),
})
declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router
  }
}

const query = new QueryClient()
createRoot(document.getElementById('root')!).render(
  <QueryClientProvider client={query}>
    <ColorModeProvider>
      <RouterProvider router={router} />
      <Toasts />
    </ColorModeProvider>
  </QueryClientProvider>,
)
if (import.meta.env.MODE !== 'desktop' && import.meta.env.PROD && 'serviceWorker' in navigator) {
  const { serviceWorker } = navigator
  // The first visit has no version to replace.
  let running = !!serviceWorker.controller
  serviceWorker.addEventListener('controllerchange', () => {
    if (running)
      notify(
        'Weirdo was updated. Reload to use the new version.',
        { label: 'Reload', run: () => location.reload() },
        true,
      )
    running = true
  })
  void serviceWorker.register('/offline.js').then((registration) =>
    // Tabs can stay open for days.
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) void registration.update().catch(() => {})
    }),
  )
}
