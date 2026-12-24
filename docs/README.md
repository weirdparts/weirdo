# Docs site

This directory holds the source for https://docs.weirdware.net, built with
[Astro](https://astro.build) and [Starlight](https://starlight.astro.build).

## Run it

You need Node 22.23 or newer and pnpm.

```sh
cd docs
pnpm install
pnpm dev
```

`pnpm dev` serves the site at http://localhost:4321 and reloads as you edit.
To check everything CI checks, run this from the repository root:

```sh
sh scripts/check-docs.sh
```

The script checks relative links in repository Markdown, installs from the
lockfile and builds the site. The build fails on broken internal links.

## Deploy to docs.weirdware.net

[Deploy websites](../.github/workflows/deploy.yml) runs on every push to
`main`, including merges. It builds the docs with the live IDE links enabled,
checks the USB uploader and runs the IDE tests. Both builds must pass before
the production job applies pending D1 migrations and publishes the IDE and
docs. It checks that the public pages match the builds and the API responds.

To retry a deployment, run **Deploy websites** from GitHub Actions on
`main`. Older commits are skipped if the branch has advanced. For a rollback,
revert the change on `main`. Keep D1 migrations compatible with the preceding
Worker because reverting code does not undo a database migration.

### Production credentials

Restrict the GitHub `production` environment to the `main` branch. Set
both `CLOUDFLARE_ACCOUNT_ID` and `CLOUDFLARE_API_TOKEN` as environment secrets. Use a Weirdware
[account API token](https://developers.cloudflare.com/fundamentals/api/get-started/account-owned-tokens/)
with permission to deploy both Workers and their assets and apply migrations
to the `weirdware-ide` database. CI leaves the existing custom domains in place. Keep GitHub login and Better Auth secrets on the Worker.

For a read-only check, run **Deploy websites** on `main` with **Check
Cloudflare access without building or deploying** selected. It checks both
Workers and the app database. Only a deployment tests
write access.

### Manual deployment

Use the Weirdware Cloudflare account and the Wrangler CLI installed with the
IDE. From the repository root, run

```sh
pnpm --dir app install --frozen-lockfile
PUBLIC_WEIRDWARE_IDE=true sh scripts/check-docs.sh
(cd docs && ../app/node_modules/.bin/wrangler deploy --strict --no-autoconfig)
```

The build flag enables links that open tutorial projects in the live IDE.
The `weirdware-docs` Worker serves only `docs/dist/`.

## Where things live

- `src/content/docs/`: the pages, written in Markdown or MDX. List new pages in the
  sidebar in `astro.config.mjs`.
- `src/components/`: site components. `DatasheetIndex.astro` groups manuals by part.
- `src/data/datasheets.json`: the datasheet manifest. Use `external: true` to link
  to the source. The build checks the size and SHA-256 of local documents
  in `public/datasheets/` and rejects unlisted PDFs.
- `src/styles/weird.css`: colors and type, shared with the weirdware site.
- `astro.config.mjs`: sidebar, header, footer and link validation.

Link between pages with absolute paths and a trailing slash, such as
`/boards/chiare/`. Link to repository files with their GitHub URLs.

## Writing a first project

Start with something the reader can see or change. Introduce a new term
when it helps them take the next step. For example, show how an FPGA can
keep a light blinking while the processor waits for a sensor. Put the
chip number and memory sizes in the reference.

Read the instructions with the board in hand. Say which side faces up,
name the folder and file to edit, and tell readers how to recognize
success before asking them to continue. Finish with one change they can
try and the result to look for.

## Board coverage

Give readers one small project per supported board, with a list of what
they need, the files to edit and what they should see. Keep the second
project in `examples/` and the pinouts in `reference/pinouts.mdx`.

Link each project to the relevant [Rust HAL guide](src/content/docs/hal/index.mdx).
Keep the CLI reference and bench notes in the repository's
[technical reference](reference/README.md). Update links to the new address when
you move a page.

Keep Chiare, Diretta, Aria and custom configurations in the board navigation.
The CLI catalog and the public guides serve different purposes. Verify chip
IDs and runtime options against `weirdo init` before adding commands.
Place board-specific test setups and factory procedures in `internal/`.
Use `archived: true` in the datasheet manifest for material that should
retain its original URL and checksum without appearing in site indexes.

## Updating a pinout

The maps in [BoardPinout.astro](src/components/BoardPinout.astro) follow
the `Castell` footprint in each first-run KiCad PCB in `weird.parts`.
Check every pad against the board revision, including repeated grounds
and unconnected pads. Use the pin names accepted by weirdo.

Render the component side in KiCad with USB at the top, orthographic
projection and a transparent background. Trim to the board outline and
save the WebP in `public/pinouts/`. Update the image dimensions and
check the lines at phone and desktop widths. Both the labels and the
bottom connectors depend on the board being eight side-pad pitches wide.

## Maintaining the Rust HAL guides

Start in `src/content/docs/hal/` for the worked projects, board settings
and AG32 circuits. The CH32X035 and D121 peripheral guides live in
`src/content/docs/chips/`. Shared Rust topics live in `rust.md` and `rust/`
alongside those folders. Link to the guide from other pages so each
example has one source.

Run the example check from the repository root with `weirdo` on your
path, or set `WEIRDO` to the path of a local build.

```sh
python3 scripts/check-hal-guides.py
```

The script takes code blocks directly from the guides, creates temporary
projects and builds them for all five supported parts. It can download
toolchains and dependencies. It never flashes a board. If you change
how an example fits into its template or reorder code blocks, update
the check too.

## App screenshots

`src/assets/ide/` holds a light and a dark WebP for each screenshot in the
[Using Weirdo](src/content/docs/ide/index.mdx) guides. Take new ones when the
layout or button names change. Use a 1200 by 760 window at 2x, and add them
with `Screenshot.astro`. Check menu names against `app/src-tauri/src/desktop.rs`
and shortcuts against `app/src/Studio.tsx`.

## Development records

`internal/` holds development notes, validation logs and test firmware. It is
not part of the site. Scripts and tests refer to its paths, so leave its layout
alone.

## Interactive board lessons

[BoardLab](src/components/BoardLab.astro) adds optional USB controls to
the Diretta and Chiare blink tutorials and Chiare's serial example. Keep the terminal
instructions usable without JavaScript. See [Weirdo Web](../web/README.md)
to regenerate the prebuilt programs or test the browser library.
