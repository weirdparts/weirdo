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
import './style.css'

const root = createRootRoute({
  errorComponent: ({ error }) => (
    <main className="p-8">
      {String(error)} <Link to="/">Open projects</Link>
    </main>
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
    </ColorModeProvider>
  </QueryClientProvider>,
)
if (import.meta.env.MODE !== 'desktop' && import.meta.env.PROD && 'serviceWorker' in navigator)
  void navigator.serviceWorker.register('/offline.js')
