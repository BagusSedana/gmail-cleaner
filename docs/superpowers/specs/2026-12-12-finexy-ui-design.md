# Finexy Bento Dashboard UI Redesign — Design Spec

## Intent & Goal
Redesign `ui/index.html` (shared across the Tauri v2 Rust desktop app and `node cli.js ui`) to match the Finexy Bento dashboard aesthetic and UX structure while preserving 100% of existing security controls (strict Tauri CSP, zero external dependencies/CDNs, dual-mode IPC/HTTP adapter) and email-cleaning workflows.

## Approaches Considered
1. **Full Finexy Bento Layout & Visual System (Selected):** Re-architect the page into Finexy's unified top capsule bar, left vertical icon capsules (including Light/Dark toggle), 3-card top Bento row (Filter + Quick Recipe mini-cards, 2x2 Metric Quad with orange-coral gradient hero tile, and charcoal + orange-hatched vertical capsule bar chart for Top Senders), and 2-card bottom Bento row (left stack: Trash confirmation with diagonal-hatched progress bar + dark/orange Riwayat batch cards; right wide card: Hasil Preview table with live search box).
2. **Surface Skin Over Legacy 3-Column Layout (Rejected):** Keeps narrow center preview table and plain donut chart; fails to match the reference proportions and visual signature.

## Visual & Functional Decisions
- **Palette:** Light canvas `#f3f4f6`, white cards `#ffffff`, recessed trays `#f6f7f9`, primary ink `#16181d`, Finexy orange-coral `#f25f2c` (`#ff7d4d -> #ef5423` hero gradient), charcoal `#18191e`, mint badge `#e7f7ee`/`#15803d`, plus full `[data-theme="dark"]` palette toggled from the top-left rail capsule.
- **Zero Inline Style Attributes:** All static styles live in `<style>`; dynamic bar dimensions use DOM `element.style.width` / `element.style.height` so Tauri's hashed `style-src` CSP never blocks styling.
- **Interactive Additions:**
  - Light/Dark theme capsule (`#themeLightBtn`, `#themeDarkBtn`) setting `document.documentElement.dataset.theme`.
  - Unified top pill track (`Semua`, `> 1 tahun`, `> 3 tahun`, `> 5 tahun`, `> 10 tahun`).
  - 2x2 Metric Quad (`#count`, `#statSample`, `#statSenders`, `#statHistory` total emails logged in Riwayat).
  - Vertical capsule bar chart (`#senderBars`) with charcoal + diagonal-hatched orange segments per top sender.
  - Client-side live search (`#previewSearch`) filtering `lastSample` rows by sender/subject/date without extra Gmail API calls.
