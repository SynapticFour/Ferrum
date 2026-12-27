# Ferrum Web UI

React 18 + TypeScript + Vite frontend for the Ferrum GA4GH platform.

## Stack

- **Vite** – build tool
- **React 18** + **TypeScript**
- **TailwindCSS** + **shadcn/ui** (Radix-based components)
- **TanStack Query** – server state
- **TanStack Router** – routing
- **Recharts** – charts
- **Zustand** – client state (theme, auth)
- **Monaco Editor** – JSON workflow params (optional)

## Pages

| Path | Purpose |
|------|--------|
| `/` | Dashboard – summary cards, storage donut, run history, health badges |
| `/data` | Data Browser – DRS objects table, **file upload** (`POST /api/v1/ingest/upload`), optional Crypt4GH checkbox, object detail |
| `/workflows` | Workflow Center – WES runs list, submit form, run detail + logs. When `compute.tes_allowed_images` is set, **Available analyses** lists only those images and starts them with `POST /ga4gh/tes/v1/tasks` (the Docker TES allow-list). That list is not a Passport visa. |
| `/tools` | Tool Registry – TRS tools grid |
| `/beacon` | Beacon Explorer – variant query, chromosome range, results |
| `/access` | Access Management – datasets, visa grants, passport viewer, and **My requests and access** (request, status, decided by, expires). Empty state when ADS is not configured. |
| `/settings` | Settings – config viewer, storage, keys, profile |

## Development

```bash
npm install
npm run dev
```

Runs at `http://localhost:5173`. API requests are proxied to `http://localhost:8080` (gateway), including **`/api/*`** (Lab Kit ingest), `/ga4gh/*`, and `/access/*`.

`npm test` runs the visitor-gap unit tests (request list, assistant link, allow-listed analyses).

## Build

```bash
npm run build
```

Output in `dist/`. Serve with the gateway under `/ui` or any static host.

## Auth

GA4GH Passport JWT is held in the Zustand store and mirrored into `sessionStorage`
under `ferrum.passport` (`src/lib/auth.ts`), so a reload and in-app navigation keep the
session and closing the tab ends it. It is a bearer credential for controlled-access
data, so it is deliberately not put in `localStorage`, which would outlive the browser
being closed; a session meant to last longer is re-acquired through the silent-renew
path rather than from a copy left in the browser. A token written by a build before
2026-12-27 is read from `localStorage` once, moved to `sessionStorage` and cleared, and
a sign-out clears both. Set via `useAuthStore.getState().setPassport(jwt)`. The API client sends `Authorization: Bearer <jwt>` when present.
