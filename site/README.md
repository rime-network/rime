# Rime (RIME) website

The site uses React, TypeScript and Vite. React Router handles navigation and loads each page on demand. Run all commands from `site/` with the installed dependencies.

## Development and build

```sh
npm run dev
npm run lint
npm run build
npm run preview
```

The build runs `tsc -b` before Vite generates `dist/`. Build before previewing. Keep `docs/whitepaper.md` and `site/` in their repository locations during development and builds. Vite bundles the whitepaper with the page, so only `dist/` is needed for deployment.

## Routing and deployment

The default BrowserRouter mode assumes deployment at the site root. Configure the server to fall back to `index.html` for page requests without a matching static file, such as `/mine`. React displays the 404 page for unmatched routes.

For static hosting or deployment under a subdirectory, use HashRouter. Vite uses `./` as the asset base, and URLs look like `/#/mine`. Restart the development server or rebuild after switching modes.

```sh
VITE_ROUTER=hash npm run dev
VITE_ROUTER=hash npm run build
```

You can also set `VITE_ROUTER=hash` in `site/.env.local`. Remove the setting and restart or rebuild to restore the default. Use React Router’s `Link` for internal links. The same syntax works in both modes, including `to="/whitepaper#sec-8-4"`.

## Adding a page

1. Create a default-exported React component in `src/pages/`. Reuse headings, links and other components from `src/components/`.
2. Add a route before the wildcard in `src/routes.tsx`. For a new `src/pages/Example.tsx`, use the following entry.

   ```tsx
   { path: '/example', label: 'Example', title: 'Example page', Page: lazy(() => import('./pages/Example')) },
   ```

3. The navigation uses `label` automatically. Set it to `null` to hide the entry. `src/layouts/SiteLayout.tsx` handles document titles, the footer, loading and anchor positioning. The home page places navigation below the hero.
4. Shared styles and variables live in `src/styles/global.css`. Keep page styles in `src/styles/`, import them from the corresponding page and scope them with a page class.

## Copy and node data

- Use only the [whitepaper](../docs/whitepaper.md) and [repository README](../README.md) for project facts. Keep structured English copy by page in `src/content/`. Distinguish implemented features from design goals. Keep node examples consistent with the networking test commands in the repository README.
- `src/content/whitepaper.ts` imports the English whitepaper via `?raw` and replaces its static contents list with navigation generated from level-two and level-three headings. Section `8.4` becomes `sec-8-4`. Check internal links whenever section numbers change. The English whitepaper is the only file outside the site directory added to the development server’s `server.fs.allow`.
- `getCurrentRound()` in `src/lib/puzzle.ts` currently returns `null` without a network request. When connecting a node, map the RPC response there to the problem, phase and standings in `PuzzleRound`. The example round in `src/content/puzzle.ts` is separate from live data.
- After changes, run the build and lint checks. Check direct links in both routing modes, whitepaper navigation, keyboard access, narrow-screen tables and reduced motion.
