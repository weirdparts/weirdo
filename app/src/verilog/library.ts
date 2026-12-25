import { block } from './blocks'

const files = import.meta.glob<string>('../../../crates/weirdo-core/src/blocks/*.sv', {
  query: '?raw',
  import: 'default',
  eager: true,
})
/** The ready-made modules of `weirdo block`. */
export const library = Object.entries(files).map(([path, text]) =>
  block(path.split('/').at(-1)!.replace('.sv', ''), text),
)
