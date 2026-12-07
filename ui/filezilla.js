/* ==========================================================
   RBWStudio — Host Explorer (FileZilla Dual-Pane Controller)
   ========================================================== */
(function () {
  "use strict";

  const PAGE_BATCH_SIZE = 250;
  const LS_QUEUE_HEIGHT = "rbw_fz_queue_height";
  const LS_SELECTED_SITE = "rbw_fz_selected_site";
  const LS_EXT_AUTO_SAVE = "rbw_fz_ext_auto_save";

  function getInvoke() {
    return window.__TAURI__?.core?.invoke || null;
  }

  function getListen() {
    return window.__TAURI__?.event?.listen || null;
  }

  function getDialog() {
    return window.__TAURI__?.dialog || null;
  }

  async function fzInvoke(cmd, args = {}) {
    const inv = getInvoke();
    if (!inv) throw new Error("Tauri API unavailable");
    return await inv(cmd, args);
  }

  function escHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function genId(prefix = "id") {
    return `${prefix}_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 7)}`;
  }

  function formatBytes(bytes) {
    const n = Number(bytes || 0);
    if (n <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB", "TB"];
    const i = Math.min(units.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
    return (n / Math.pow(1024, i)).toFixed(i === 0 ? 0 : 1) + " " + units[i];
  }

  function formatMtime(ts) {
    const n = Number(ts || 0);
    if (!n) return "—";
    const d = new Date(n * 1000);
    const pad = (x) => String(x).padStart(2, "0");
    return `${pad(d.getDate())}/${pad(d.getMonth() + 1)}/${d.getFullYear()} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function joinLocalPath(base, name) {
    const b = String(base || "").replace(/[\\/]+$/, "");
    const sep = b.includes("/") && !b.includes("\\") ? "/" : "\\";
    if (!b) return name;
    if (/^[A-Za-z]:$/.test(b)) return `${b}${sep}${name}`;
    return `${b}${sep}${name}`;
  }

  function joinRemotePath(base, name) {
    const b = String(base || "/").replace(/\/+$/, "") || "/";
    const n = String(name || "").replace(/^\/+/, "");
    if (!n) return b;
    return b === "/" ? `/${n}` : `${b}/${n}`;
  }

  const FZ_ICONS = {
    zap: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg>`,
    arrowUp: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>`,
    folderPlus: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 10v6"/><path d="M9 13h6"/><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>`,
    filePlus: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M12 18v-6"/><path d="M9 15h6"/></svg>`,
    refresh: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>`,
    upload: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/></svg>`,
    download: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>`,
    package: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="m7.5 4.27 9 5.15"/><path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/></svg>`,
    edit: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>`,
    rename: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/></svg>`,
    trash: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/></svg>`,
    shield: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/></svg>`,
    link: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/></svg>`,
    copy: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>`,
    folderOpen: `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="m6 14 1.45-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.55 6a2 2 0 0 1-1.94 1.5H4a2 2 0 0 1-2-2V5c0-1.1.9-2 2-2h3.93a2 2 0 0 1 1.66.9l.82 1.2a2 2 0 0 0 1.66.9H18a2 2 0 0 1 2 2v2"/></svg>`,
  };

  function getEntryIconSvg(entry) {
    if (entry.isDir) {
      return `<svg class="fz-ic-dir" width="15" height="15" viewBox="0 0 24 24" fill="rgba(245, 158, 11, 0.16)" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>`;
    }
    const low = entry.name.toLowerCase();
    if (/\.(png|jpg|jpeg|webp|gif|svg|ico)$/.test(low)) {
      return `<svg class="fz-ic-img" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>`;
    }
    if (/\.(zip|rar|7z|tar|gz)$/.test(low)) {
      return `<svg class="fz-ic-zip" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M16 22h2a2 2 0 0 0 2-2V7l-5-5H6a2 2 0 0 0-2 2v18"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><circle cx="10" cy="20" r="2"/><path d="M10 7V6"/><path d="M10 12v-1"/><path d="M10 18v-2"/></svg>`;
    }
    if (/\.(php|js|ts|css|html|json|sql|env|xml|yml|md)$/.test(low)) {
      return `<svg class="fz-ic-code" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="m10 13-2 2 2 2"/><path d="m14 17 2-2-2-2"/></svg>`;
    }
    return `<svg class="fz-ic-file" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/></svg>`;
  }

  const state = {
    initialized: false,
    demoServers: [],
    customTree: [],
    wwwRoot: "",
    defaultDemoId: "",
    selectedQuickSiteKey: "",
    tempSiteOverride: null,
    smSelectedKey: "__root_demo__",
    smCollapsed: new Set(),
    smDirty: false,
    connected: false,
    serverKey: "",
    activeServer: null,
    engineLabel: "Chưa kết nối",
    isTls: false,
    poolIdle: 0,
    lastConnError: "",
    lastConnErrorAt: "",
    lastConnIssueType: "",
    activePane: "local",
    local: {
      path: "",
      parent: "",
      entries: [],
      filtered: [],
      renderedCount: 0,
      selected: new Set(),
      lastClickedIdx: -1,
      sortBy: "name",
      sortAsc: true,
      filter: "",
      roots: { drives: [], bookmarks: [] },
      navSeq: 0,
    },
    remote: {
      path: "/",
      entries: [],
      filtered: [],
      renderedCount: 0,
      selected: new Set(),
      lastClickedIdx: -1,
      sortBy: "name",
      sortAsc: true,
      filter: "",
      navSeq: 0,
    },
    queue: {
      active: 0,
      queued: 0,
      completed: 0,
      failed: 0,
      total: 0,
      totalBytes: 0,
      transferredBytes: 0,
      speedBps: 0,
      jobs: [],
      prevActive: 0,
      prevFailed: 0,
      collapsed: false,
      activeTab: "active",
    },
    editTarget: null,
    chmodTargets: [],
    dragSession: null,
    springTimer: null,
    suppressClickUntil: 0,
    extChangeQueue: [],
    activeExtPrompt: null,
    autoSaveExt: localStorage.getItem(LS_EXT_AUTO_SAVE) === "1",
    history: [],
    historySeq: 0,
  };

  function getEl(id) {
    return document.getElementById(id);
  }

  function renderShellMarkup() {
    const host = getEl("tab-filezilla");
    if (!host || host.dataset.fzMounted === "1") return;
    host.dataset.fzMounted = "1";

    host.innerHTML = `
      <div class="fz-shell">
        <!-- Clean FileZilla-style Toolbar -->
        <div class="fz-toolbar">
          <div class="fz-toolbar-row">
            <div class="fz-brand-pill">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><rect x="2" y="3" width="20" height="8" rx="2"/><rect x="2" y="13" width="20" height="8" rx="2"/><line x1="6" y1="7" x2="6.01" y2="7"/><line x1="6" y1="17" x2="6.01" y2="17"/></svg>
              <span>Host Explorer</span>
            </div>

            <button type="button" class="btn btn-ghost btn-sm" id="fzBtnOpenSiteManager" style="height:30px;gap:6px" title="Quản lý danh sách Host phân cấp (FileZilla Site Manager)">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>
              <span>Quản lý Host</span>
            </button>

            <div class="fz-field-inline">
              <select id="fzQuickSiteSelect" class="fz-select" style="min-width:200px;max-width:280px" title="Chọn Host để kết nối"></select>
            </div>

            <button type="button" class="btn btn-primary btn-sm" id="fzBtnConnect" style="height:30px">Kết nối</button>
            <button type="button" class="btn btn-ghost btn-sm" id="fzBtnDisconnect" style="height:30px;display:none">Ngắt</button>

            <button type="button" id="fzEngineBadge" class="fz-engine-badge" title="Bấm để xem trạng thái & kiểm tra kết nối"><span class="fz-dot"></span><span id="fzEngineText">Chưa kết nối</span></button>

            <span class="fz-spacer"></span>

            <label class="fz-toggle-chip" title="Tự nén 1 file Zip khi upload từ 15 file trở lên lên host có DirectAdmin (nhanh gấp 10-30 lần)">
              <input type="checkbox" id="fzChkAutoZip" checked />
              <span style="display:inline-flex;align-items:center;gap:4px">${FZ_ICONS.zap} Auto-Zip</span>
            </label>

            <label class="fz-toggle-chip" title="Tự động lưu đè lên Host ngay khi bạn Ctrl+S trong Code Editor ngoài mà không cần hỏi xác nhận (Mặc định tắt)">
              <input type="checkbox" id="fzChkAutoSaveExt" />
              <span>Auto-Lưu Host</span>
            </label>

            <div class="fz-field-inline" title="Cách xử lý khi file đích đã tồn tại">
              <label>Trùng file</label>
              <select id="fzConflictPolicy" class="fz-select" style="width:128px">
                <option value="overwrite">Ghi đè</option>
                <option value="if_newer">Mới hơn mới đè</option>
                <option value="skip">Bỏ qua file trùng</option>
              </select>
            </div>
          </div>
        </div>

        <!-- Dual Pane Workspace -->
        <div class="fz-workspace" id="fzWorkspace">
          <!-- LOCAL PANE -->
          <div class="fz-pane" id="fzPaneLocal" tabindex="0">
            <div class="fz-pane-drop-overlay"><span>⬇ Thả vào đây để Download về Local</span></div>
            <div class="fz-pane-head">
              <div class="fz-pane-title-row">
                <div class="fz-pane-title">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/></svg>
                  <span>MÁY TÍNH (LOCAL)</span>
                </div>
                <div class="fz-quick-roots" id="fzLocalRoots"></div>
              </div>
              <div class="fz-nav-row">
                <button type="button" class="fz-icon-btn" id="fzLocalUpBtn" title="Thư mục cha (Backspace)">${FZ_ICONS.arrowUp} Lên</button>
                <input type="text" class="fz-path-input" id="fzLocalPathInput" spellcheck="false" />
                <input type="text" class="fz-filter-input" id="fzLocalFilter" placeholder="Lọc nhanh..." />
                <button type="button" class="fz-icon-btn" id="fzLocalMkdirBtn" title="Tạo thư mục mới">${FZ_ICONS.folderPlus} Thư mục</button>
                <button type="button" class="fz-icon-btn" id="fzLocalNewFileBtn" title="Tạo tệp mới">${FZ_ICONS.filePlus} Tệp</button>
                <button type="button" class="fz-icon-btn" id="fzLocalRefreshBtn" title="Làm mới (F5)">${FZ_ICONS.refresh}</button>
              </div>
              <div class="fz-breadcrumb" id="fzLocalBreadcrumb"></div>
            </div>

            <div class="fz-table-wrap" id="fzLocalTableWrap">
              <table class="fz-table">
                <thead>
                  <tr>
                    <th class="fz-col-name" data-pane="local" data-sort="name">Tên ▾</th>
                    <th class="fz-col-size" data-pane="local" data-sort="size">Size</th>
                    <th class="fz-col-mtime" data-pane="local" data-sort="mtime">Ngày sửa</th>
                  </tr>
                </thead>
                <tbody id="fzLocalTbody"></tbody>
              </table>
              <div id="fzLocalEmpty" class="fz-empty" style="display:none">Thư mục trống</div>
            </div>

            <div class="fz-pane-footer">
              <span id="fzLocalCountText">0 mục</span>
              <span id="fzLocalSelText">Chưa chọn</span>
            </div>
          </div>

          <!-- CENTER ACTIONS + SPLITTER -->
          <div class="fz-center-actions">
            <button type="button" class="fz-xfer-btn" id="fzBtnUploadSelected" title="Upload mục đã chọn lên Host (→)" disabled>
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4"><polyline points="9 18 15 12 9 6"/></svg>
            </button>
            <div class="fz-splitter" id="fzSplitter" title="Kéo để thay đổi độ rộng 2 khung"></div>
            <button type="button" class="fz-xfer-btn" id="fzBtnDownloadSelected" title="Download mục đã chọn về Local (←)" disabled>
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4"><polyline points="15 18 9 12 15 6"/></svg>
            </button>
          </div>

          <!-- REMOTE PANE -->
          <div class="fz-pane" id="fzPaneRemote" tabindex="0">
            <div class="fz-pane-drop-overlay"><span>⬆ Thả vào đây để Upload lên Host</span></div>
            <div class="fz-pane-head">
              <div class="fz-pane-title-row">
                <div class="fz-pane-title">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/></svg>
                  <span>MÁY CHỦ (REMOTE HOST)</span>
                </div>
                <div class="fz-quick-roots" id="fzRemoteRoots">
                  <button type="button" class="fz-root-chip" data-rpath="/">/</button>
                  <button type="button" class="fz-root-chip" data-rpath="/domains">/domains</button>
                  <button type="button" class="fz-root-chip" id="fzRemoteHomeChip">Home Root</button>
                </div>
              </div>
              <div class="fz-nav-row">
                <button type="button" class="fz-icon-btn" id="fzRemoteUpBtn" title="Thư mục cha" disabled>${FZ_ICONS.arrowUp} Lên</button>
                <input type="text" class="fz-path-input" id="fzRemotePathInput" spellcheck="false" value="/" />
                <input type="text" class="fz-filter-input" id="fzRemoteFilter" placeholder="Lọc nhanh..." />
                <button type="button" class="fz-icon-btn" id="fzRemoteMkdirBtn" title="Tạo thư mục trên Host" disabled>${FZ_ICONS.folderPlus} Thư mục</button>
                <button type="button" class="fz-icon-btn" id="fzRemoteNewFileBtn" title="Tạo tệp mới trên Host" disabled>${FZ_ICONS.filePlus} Tệp</button>
                <button type="button" class="fz-icon-btn" id="fzRemoteRefreshBtn" title="Làm mới (bỏ qua cache)" disabled>${FZ_ICONS.refresh}</button>
              </div>
              <div class="fz-breadcrumb" id="fzRemoteBreadcrumb"></div>
            </div>

            <div class="fz-table-wrap" id="fzRemoteTableWrap">
              <table class="fz-table">
                <thead>
                  <tr>
                    <th class="fz-col-name" data-pane="remote" data-sort="name">Tên ▾</th>
                    <th class="fz-col-size" data-pane="remote" data-sort="size">Size</th>
                    <th class="fz-col-perms">Quyền</th>
                    <th class="fz-col-mtime" data-pane="remote" data-sort="mtime">Ngày sửa</th>
                  </tr>
                </thead>
                <tbody id="fzRemoteTbody"></tbody>
              </table>
              <div id="fzRemoteEmpty" class="fz-empty">Chọn Host ở thanh trên (hoặc mở <b>Quản lý Host</b>) và nhấn <b>Kết nối</b></div>
            </div>

            <div class="fz-pane-footer">
              <span id="fzRemoteCountText">0 mục</span>
              <span id="fzRemoteSelText">Chưa kết nối</span>
            </div>
          </div>
        </div>

        <!-- Queue Resizer Handle -->
        <div class="fz-queue-resizer" id="fzQueueResizer" title="Kéo lên / xuống để thay đổi kích thước Hàng đợi"><span></span></div>

        <!-- Transfer Queue Drawer -->
        <div class="fz-queue" id="fzQueueDrawer">
          <div class="fz-queue-head">
            <span class="fz-queue-title">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><polyline points="22 12 18 12 15 21 9 3 6 12 2 12"/></svg>
              Hàng đợi
            </span>
            <div class="fz-queue-tabs" id="fzQueueTabs">
              <button type="button" class="fz-queue-tab is-active" data-qtab="active">Đang chạy <span class="fz-qtab-badge" id="fzQBadgeActive">0</span></button>
              <button type="button" class="fz-queue-tab" data-qtab="done">Đã xong <span class="fz-qtab-badge" id="fzQBadgeDone">0</span></button>
              <button type="button" class="fz-queue-tab" data-qtab="failed">Lỗi <span class="fz-qtab-badge is-danger" id="fzQBadgeFailed">0</span></button>
              <button type="button" class="fz-queue-tab" data-qtab="history">Lịch sử <span class="fz-qtab-badge" id="fzQBadgeHistory">0</span></button>
            </div>
            <div class="fz-queue-stats" id="fzQueueStatsText">Sẵn sàng</div>
            <span class="fz-speed-pill" id="fzQueueSpeedPill" style="display:none">0 KB/s</span>
            <span class="fz-spacer"></span>
            <button type="button" class="fz-icon-btn fz-btn-undo-quick" id="fzBtnUndoLastMove" style="height:24px;display:none" title="Hoàn tác thao tác di chuyển / đổi tên gần nhất">↶ Hoàn tác</button>
            <button type="button" class="fz-icon-btn" id="fzBtnRetryFailed" style="height:24px;display:none;color:var(--primary-text)">${FZ_ICONS.refresh} Chạy lại tất cả lỗi</button>
            <button type="button" class="fz-icon-btn" id="fzBtnCancelAll" style="height:24px;display:none;color:var(--danger-text)">Hủy tất cả</button>
            <button type="button" class="fz-icon-btn" id="fzBtnClearQueue" style="height:24px">Xóa mục xong</button>
            <button type="button" class="fz-icon-btn" id="fzBtnCollapseQueue" style="height:24px" title="Thu gọn / Mở rộng">▾</button>
          </div>
          <div class="fz-queue-progress-track">
            <div class="fz-queue-progress-fill" id="fzQueueProgressFill"></div>
          </div>
          <div class="fz-queue-body">
            <table class="fz-queue-table">
              <thead>
                <tr>
                  <th style="width:106px">Hướng</th>
                  <th style="width:170px">Tên tệp</th>
                  <th>Đích đến</th>
                  <th style="width:74px">Size</th>
                  <th style="width:255px">Trạng thái</th>
                  <th style="width:88px">Thao tác</th>
                </tr>
              </thead>
              <tbody id="fzQueueTbody">
                <tr><td colspan="6" style="text-align:center;color:var(--text-3);padding:18px">Chưa có tiến trình truyền tải nào</td></tr>
              </tbody>
            </table>
          </div>
        </div>
      </div>

      <!-- Context Menu -->
      <div class="fz-ctx-menu" id="fzCtxMenu"></div>

      <!-- Hierarchical Site Manager Modal (FileZilla style) -->
      <div class="modal-backdrop" id="fzModalSiteManager">
        <div class="modal-dialog lg">
          <div class="modal-header">
            <span style="display:inline-flex;align-items:center;gap:8px">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="2" y="3" width="20" height="8" rx="2"/><rect x="2" y="13" width="20" height="8" rx="2"/><line x1="6" y1="7" x2="6.01" y2="7"/><line x1="6" y1="17" x2="6.01" y2="17"/></svg>
              Quản lý danh sách Host (Site Manager)
            </span>
            <button class="icon-btn ghost" id="fzSmCloseBtn">✕</button>
          </div>
          <div class="modal-body" style="padding:14px 16px">
            <div class="fz-sm-layout">
              <!-- Left Tree -->
              <div class="fz-sm-tree-pane">
                <div class="fz-sm-tree-head">
                  <span>Cấu trúc kết nối</span>
                  <span style="font-size:10.5px;color:var(--text-3);font-weight:500">Phân cấp riêng</span>
                </div>
                <div class="fz-sm-tree-list" id="fzSmTreeList"></div>
                <div class="fz-sm-tree-actions">
                  <button type="button" class="fz-icon-btn" id="fzSmBtnNewFolder">+ Thư mục</button>
                  <button type="button" class="fz-icon-btn" id="fzSmBtnNewSite">+ Thêm Host</button>
                  <button type="button" class="fz-icon-btn" id="fzSmBtnDuplicate">Nhân bản</button>
                  <button type="button" class="fz-icon-btn" id="fzSmBtnDelete" style="color:var(--danger-text)">Xóa mục</button>
                </div>
              </div>

              <!-- Right Inspector/Form -->
              <div class="fz-sm-form-pane" id="fzSmFormPane"></div>
            </div>
          </div>
          <div class="modal-footer between" style="justify-content:space-between">
            <span id="fzSmDirtyHint" style="font-size:11.5px;color:var(--text-3)">Server Demo chỉ đọc • Máy chủ của tôi lưu riêng tại data/fz_sites.json</span>
            <div style="display:flex;gap:8px">
              <button class="btn btn-ghost" id="fzSmCancelBtn">Đóng</button>
              <button class="btn btn-ghost" id="fzSmSaveOnlyBtn">Lưu danh sách</button>
              <button class="btn btn-primary" id="fzSmConnectNowBtn">Lưu &amp; Kết nối ngay</button>
            </div>
          </div>
        </div>
      </div>

      <!-- Quick Text Editor Modal -->
      <div class="modal-backdrop" id="fzModalEditor">
        <div class="modal-dialog lg" style="max-width:860px;width:92%">
          <div class="modal-header">
            <span id="fzEditorTitle">Chỉnh sửa tệp</span>
            <button class="icon-btn ghost" id="fzEditorCloseBtn">✕</button>
          </div>
          <div class="modal-body">
            <div class="path-hint" id="fzEditorPathHint"></div>
            <textarea class="code-editor" id="fzEditorTextarea" spellcheck="false" style="height:420px;font-family:ui-monospace,Consolas,monospace;font-size:12.5px"></textarea>
          </div>
          <div class="modal-footer">
            <button class="btn btn-ghost" id="fzEditorCancelBtn">Đóng</button>
            <button class="btn btn-primary" id="fzEditorSaveBtn">Lưu thay đổi (Ctrl+S)</button>
          </div>
        </div>
      </div>

      <!-- Chmod Modal -->
      <div class="modal-backdrop" id="fzModalChmod">
        <div class="modal-dialog sm" style="max-width:440px">
          <div class="modal-header">
            <span id="fzChmodTitle">Phân quyền (Chmod)</span>
            <button class="icon-btn ghost" id="fzChmodCloseBtn">✕</button>
          </div>
          <div class="modal-body">
            <div class="field">
              <label>Giá trị Octal (VD: 755 cho thư mục, 644 cho file)</label>
              <input type="text" class="input mono" id="fzChmodOctal" value="0644" maxlength="4" />
            </div>
            <div class="fz-chmod-grid">
              <div class="fz-chmod-box">
                <b>Owner</b>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="400" /> Đọc (4)</label>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="200" /> Ghi (2)</label>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="100" /> Thực thi (1)</label>
              </div>
              <div class="fz-chmod-box">
                <b>Group</b>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="040" /> Đọc (4)</label>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="020" /> Ghi (2)</label>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="010" /> Thực thi (1)</label>
              </div>
              <div class="fz-chmod-box">
                <b>Public</b>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="004" /> Đọc (4)</label>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="002" /> Ghi (2)</label>
                <label><input type="checkbox" class="fz-perm-cb" data-bit="001" /> Thực thi (1)</label>
              </div>
            </div>
          </div>
          <div class="modal-footer">
            <button class="btn btn-ghost" id="fzChmodCancelBtn">Hủy</button>
            <button class="btn btn-primary" id="fzChmodApplyBtn">Áp dụng Chmod</button>
          </div>
        </div>
      </div>

      <!-- In-App Styled Input Prompt Modal (replaces browser alert/prompt) -->
      <div class="modal-backdrop" id="fzModalPrompt">
        <div class="modal-dialog sm" style="max-width:460px;width:92%">
          <div class="modal-header">
            <span id="fzPromptTitle" style="display:inline-flex;align-items:center;gap:8px;color:var(--text)"></span>
            <button class="icon-btn ghost" id="fzPromptCloseBtn">✕</button>
          </div>
          <div class="modal-body">
            <div id="fzPromptSub" style="font-size:12px;color:var(--text-2);margin-bottom:8px;word-break:break-all"></div>
            <input type="text" class="input" id="fzPromptInput" spellcheck="false" autocomplete="off" style="width:100%;height:36px;border-radius:8px;font-size:13px" />
            <div id="fzPromptErr" style="display:none;margin-top:6px;font-size:11.5px;color:var(--danger-text)"></div>
          </div>
          <div class="modal-footer">
            <button class="btn btn-ghost" id="fzPromptCancelBtn">Hủy</button>
            <button class="btn btn-primary" id="fzPromptOkBtn">Xác nhận</button>
          </div>
        </div>
      </div>

      <!-- In-App Confirm Delete Modal -->
      <div class="modal-backdrop" id="fzModalConfirm">
        <div class="modal-dialog sm" style="max-width:460px">
          <div class="modal-header">
            <span id="fzConfirmTitle" style="color:var(--danger-text)">Xác nhận xóa</span>
            <button class="icon-btn ghost" id="fzConfirmCloseBtn">✕</button>
          </div>
          <div class="modal-body">
            <div id="fzConfirmMsg" style="font-size:13px;line-height:1.5;color:var(--text);margin-bottom:10px"></div>
            <div id="fzConfirmList" style="max-height:140px;overflow:auto;background:var(--surface-2);border:1px solid var(--border);border-radius:8px;padding:8px 10px;font-family:ui-monospace,Consolas,monospace;font-size:11.5px;color:var(--text-2)"></div>
          </div>
          <div class="modal-footer">
            <button class="btn btn-ghost" id="fzConfirmCancelBtn">Hủy</button>
            <button class="btn btn-primary" id="fzConfirmOkBtn" style="background:var(--danger);border-color:var(--danger)">Xác nhận xóa</button>
          </div>
        </div>
      </div>

      <!-- External Editor File Changed Confirm Modal (FileZilla style) -->
      <div class="modal-backdrop" id="fzModalExternalSave">
        <div class="modal-dialog sm" style="max-width:480px">
          <div class="modal-header">
            <span style="display:inline-flex;align-items:center;gap:8px;color:var(--primary-text)">
              ${FZ_ICONS.upload}
              Tệp tin đã thay đổi
            </span>
            <button class="icon-btn ghost" id="fzExtSaveCloseBtn">✕</button>
          </div>
          <div class="modal-body">
            <div style="font-size:13px;line-height:1.5;color:var(--text);margin-bottom:10px">
              Tệp <b id="fzExtSaveFileName"></b> vừa có sự thay đổi khi chỉnh sửa bằng ứng dụng ngoài. Bạn có muốn lưu (tải đè) lên Máy chủ không?
            </div>
            <div id="fzExtSaveRemotePath" style="background:var(--surface-2);border:1px solid var(--border);border-radius:8px;padding:8px 10px;font-family:ui-monospace,Consolas,monospace;font-size:11.5px;color:var(--text-2);word-break:break-all;margin-bottom:10px"></div>
            <div style="display:flex;flex-direction:column;gap:7px">
              <label style="display:inline-flex;align-items:center;gap:7px;font-size:12px;color:var(--text-2);cursor:pointer">
                <input type="checkbox" id="fzExtSaveStopWatch" />
                <span>Hoàn tất chỉnh sửa và dừng theo dõi tệp này</span>
              </label>
              <label style="display:inline-flex;align-items:center;gap:7px;font-size:12px;color:var(--primary-text);font-weight:600;cursor:pointer">
                <input type="checkbox" id="fzExtSaveAutoFuture" />
                <span>Tự động lưu lên Host cho các lần sau (không cần hỏi xác nhận)</span>
              </label>
            </div>
          </div>
          <div class="modal-footer">
            <button class="btn btn-ghost" id="fzExtSaveNoBtn">Không</button>
            <button class="btn btn-primary" id="fzExtSaveYesBtn">Có, Lưu lên Host</button>
          </div>
        </div>
      </div>
      <!-- Connection Status & Diagnostics Modal -->
      <div class="modal-backdrop" id="fzModalConnDiag">
        <div class="modal-dialog sm" style="max-width:540px;width:92%">
          <div class="modal-header">
            <span style="display:inline-flex;align-items:center;gap:8px">
              <span id="fzDiagHeaderDot" class="fz-dot" style="width:9px;height:9px;border-radius:50%;background:var(--text-3)"></span>
              Trạng thái &amp; Kiểm tra kết nối
            </span>
            <button class="icon-btn ghost" id="fzDiagCloseBtn">✕</button>
          </div>
          <div class="modal-body">
            <div id="fzDiagHostSummary" style="background:var(--surface-2);border:1px solid var(--border);border-radius:9px;padding:10px 12px;margin-bottom:10px;font-size:12px;line-height:1.5"></div>
            <div id="fzDiagLastErrBox" style="display:none;background:rgba(239,68,68,0.1);border:1px solid rgba(239,68,68,0.35);color:var(--danger-text);border-radius:9px;padding:9px 11px;margin-bottom:10px;font-size:12px;line-height:1.45"></div>
            <div id="fzDiagStepsList" style="display:flex;flex-direction:column;gap:8px"></div>
          </div>
          <div class="modal-footer" style="justify-content:space-between">
            <span id="fzDiagOverallHint" style="font-size:11.5px;color:var(--text-3)"></span>
            <div style="display:flex;gap:8px">
              <button class="btn btn-ghost" id="fzDiagCloseBtn2">Đóng</button>
              <button class="btn btn-primary" id="fzDiagRunBtn">Kiểm tra lại</button>
            </div>
          </div>
        </div>
      </div>
      <div id="fzDragGhost" class="fz-drag-ghost" style="display:none" aria-hidden="true"></div>
    `;
  }

  // ---------- Site Tree Helpers ----------
  function flattenCustomSites(nodes, prefix = "") {
    const out = [];
    for (const n of nodes || []) {
      if (n.nodeType === "folder") {
        const nextPrefix = prefix ? `${prefix} / ${n.name}` : n.name;
        out.push(...flattenCustomSites(n.children || [], nextPrefix));
      } else if (n.nodeType === "site" && n.site) {
        out.push({
          key: `custom:${n.id}`,
          id: n.id,
          label: prefix ? `${prefix} / ${n.name}` : n.name,
          node: n,
        });
      }
    }
    return out;
  }

  function collectCustomFolders(nodes, excludeId = null, prefix = "") {
    const out = [];
    for (const n of nodes || []) {
      if (n.nodeType === "folder" && n.id !== excludeId) {
        const label = prefix ? `${prefix} / ${n.name}` : n.name;
        out.push({ id: n.id, label });
        out.push(...collectCustomFolders(n.children || [], excludeId, label));
      }
    }
    return out;
  }

  function findCustomNodeInfo(nodes, targetId, parentFolder = null) {
    for (let i = 0; i < (nodes || []).length; i++) {
      const n = nodes[i];
      if (n.id === targetId) {
        return { node: n, parentArray: nodes, index: i, parentFolder };
      }
      if (n.nodeType === "folder" && Array.isArray(n.children)) {
        const deep = findCustomNodeInfo(n.children, targetId, n);
        if (deep) return deep;
      }
    }
    return null;
  }

  function resolveServerInputByKey(key) {
    if (key && key.startsWith("demo:")) {
      const id = key.slice(5);
      const found = state.demoServers.find((s) => s.id === id);
      return found ? { ...found } : null;
    }
    if (key && key.startsWith("custom:")) {
      const id = key.slice(7);
      const info = findCustomNodeInfo(state.customTree, id);
      if (info && info.node?.site) {
        return {
          id: info.node.id,
          name: info.node.name,
          ...info.node.site,
          daUser: info.node.site.daUser || info.node.site.ftpUser || "",
        };
      }
    }
    if (key === "temp" && state.tempSiteOverride) {
      return { ...state.tempSiteOverride };
    }
    return null;
  }

  function renderQuickSiteSelect() {
    const sel = getEl("fzQuickSiteSelect");
    if (!sel) return;
    sel.innerHTML = "";

    if (state.demoServers.length > 0) {
      const grpDemo = document.createElement("optgroup");
      grpDemo.label = "☁ Server Demo (Mặc định)";
      state.demoServers.forEach((srv) => {
        const opt = document.createElement("option");
        opt.value = `demo:${srv.id}`;
        opt.textContent = srv.name || srv.ftpHost;
        grpDemo.appendChild(opt);
      });
      sel.appendChild(grpDemo);
    }

    const flatCustom = flattenCustomSites(state.customTree);
    if (flatCustom.length > 0) {
      const grpCustom = document.createElement("optgroup");
      grpCustom.label = "🗂 Máy chủ của tôi";
      flatCustom.forEach((item) => {
        const opt = document.createElement("option");
        opt.value = item.key;
        opt.textContent = item.label;
        grpCustom.appendChild(opt);
      });
      sel.appendChild(grpCustom);
    }

    if (state.tempSiteOverride) {
      const optTmp = document.createElement("option");
      optTmp.value = "temp";
      optTmp.textContent = `⚡ ${state.tempSiteOverride.name || state.tempSiteOverride.ftpHost}`;
      sel.appendChild(optTmp);
    }

    if (!sel.options.length) {
      const emptyOpt = document.createElement("option");
      emptyOpt.value = "";
      emptyOpt.textContent = "— Chưa có Host nào (Mở Quản lý Host) —";
      sel.appendChild(emptyOpt);
      state.selectedQuickSiteKey = "";
      return;
    }

    const savedKey = state.selectedQuickSiteKey || localStorage.getItem(LS_SELECTED_SITE) || "";
    const hasSaved = Array.from(sel.options).some((o) => o.value === savedKey);
    if (hasSaved) {
      sel.value = savedKey;
      state.selectedQuickSiteKey = savedKey;
    } else {
      const defDemoKey = state.defaultDemoId ? `demo:${state.defaultDemoId}` : "";
      const hasDef = Array.from(sel.options).some((o) => o.value === defDemoKey);
      sel.value = hasDef ? defDemoKey : sel.options[0].value;
      state.selectedQuickSiteKey = sel.value;
    }
  }

  async function loadSiteManagerData(preserveSelection = true) {
    try {
      const data = await fzInvoke("fz_get_site_manager_data");
      state.demoServers = data.demoServers || [];
      state.customTree = Array.isArray(data.customTree) ? data.customTree : [];
      state.wwwRoot = data.wwwRoot || state.wwwRoot;
      state.defaultDemoId = data.defaultDemoId || "";
      if (!preserveSelection) state.selectedQuickSiteKey = "";
      renderQuickSiteSelect();
    } catch (e) {
      console.error("fz_get_site_manager_data error:", e);
    }
  }

  async function saveCustomSitesToDisk() {
    await fzInvoke("fz_save_custom_sites", { customTree: state.customTree });
    state.smDirty = false;
    const hint = getEl("fzSmDirtyHint");
    if (hint) hint.textContent = "Đã lưu danh sách Host riêng tại data/fz_sites.json";
    renderQuickSiteSelect();
  }

  // ---------- Site Manager Modal UI ----------
  function openSiteManagerModal() {
    if (!state.smSelectedKey || state.smSelectedKey === "__root_demo__") {
      if (state.selectedQuickSiteKey && (state.selectedQuickSiteKey.startsWith("demo:") || state.selectedQuickSiteKey.startsWith("custom:"))) {
        state.smSelectedKey = state.selectedQuickSiteKey;
      } else if (state.demoServers.length > 0) {
        state.smSelectedKey = `demo:${state.demoServers[0].id}`;
      }
    }
    renderSiteManagerTree();
    renderSiteManagerForm();
    getEl("fzModalSiteManager")?.classList.add("open");
  }

  function renderSiteManagerTree() {
    const list = getEl("fzSmTreeList");
    if (!list) return;
    list.innerHTML = "";

    const addNodeEl = (key, label, iconHtml, depth, hasChildren, isExpanded) => {
      const row = document.createElement("div");
      row.className = "fz-sm-node" + (state.smSelectedKey === key ? " is-selected" : "");
      row.style.paddingLeft = `${8 + depth * 15}px`;

      const chev = document.createElement("span");
      chev.className = "fz-sm-chevron";
      chev.textContent = hasChildren ? (isExpanded ? "▾" : "▸") : "";
      if (hasChildren) {
        chev.onclick = (ev) => {
          ev.stopPropagation();
          if (state.smCollapsed.has(key)) state.smCollapsed.delete(key);
          else state.smCollapsed.add(key);
          renderSiteManagerTree();
        };
      }
      row.appendChild(chev);

      const ic = document.createElement("span");
      ic.style.display = "inline-flex";
      ic.innerHTML = iconHtml;
      row.appendChild(ic);

      const lbl = document.createElement("span");
      lbl.className = "fz-sm-node-label";
      lbl.textContent = label;
      lbl.title = label;
      row.appendChild(lbl);

      row.onclick = () => {
        state.smSelectedKey = key;
        renderSiteManagerTree();
        renderSiteManagerForm();
      };
      row.ondblclick = () => {
        if (key.startsWith("demo:") || key.startsWith("custom:")) {
          const info = key.startsWith("custom:") ? findCustomNodeInfo(state.customTree, key.slice(7)) : null;
          if (key.startsWith("demo:") || (info && info.node.nodeType === "site")) {
            connectFromSiteManager(key);
          }
        }
      };
      list.appendChild(row);
    };

    const cloudSvg = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/></svg>`;
    const srvSvg = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="2" y="3" width="20" height="8" rx="2"/><rect x="2" y="13" width="20" height="8" rx="2"/></svg>`;
    const folderSvg = `<svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="1" style="color:#fbbf24"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>`;

    const demoExp = !state.smCollapsed.has("__root_demo__");
    addNodeEl("__root_demo__", "Server Demo (Mặc định)", cloudSvg, 0, state.demoServers.length > 0, demoExp);
    if (demoExp) {
      state.demoServers.forEach((srv) => {
        addNodeEl(`demo:${srv.id}`, srv.name || srv.ftpHost, srvSvg, 1, false, false);
      });
    }

    const customExp = !state.smCollapsed.has("__root_custom__");
    addNodeEl("__root_custom__", "Máy chủ của tôi", folderSvg, 0, state.customTree.length > 0, customExp);
    const renderCustomChildren = (nodes, depth) => {
      for (const n of nodes || []) {
        const key = `custom:${n.id}`;
        if (n.nodeType === "folder") {
          const exp = !state.smCollapsed.has(key);
          addNodeEl(key, n.name, folderSvg, depth, (n.children || []).length > 0, exp);
          if (exp) renderCustomChildren(n.children || [], depth + 1);
        } else {
          addNodeEl(key, n.name || n.site?.ftpHost || "Host mới", srvSvg, depth, false, false);
        }
      }
    };
    if (customExp) renderCustomChildren(state.customTree, 1);

    // Update toolbar button states
    const isCustom = state.smSelectedKey.startsWith("custom:");
    const isDemoItem = state.smSelectedKey.startsWith("demo:");
    const dupBtn = getEl("fzSmBtnDuplicate");
    const delBtn = getEl("fzSmBtnDelete");
    if (dupBtn) dupBtn.disabled = !(isCustom || isDemoItem);
    if (delBtn) delBtn.disabled = !isCustom;
  }

  function parseQuickHostingText(raw) {
    const text = String(raw || "");
    const out = {};
    const hostMatch =
      text.match(/(?:host(?:\s*name)?|ftp\s*host|ip|server)\s*[:=\t]\s*([^\s,\n\r]+)/i) ||
      text.match(/\b(\d{1,3}(?:\.\d{1,3}){3})\b/);
    if (hostMatch) out.ftpHost = hostMatch[1].trim();

    const userMatch = text.match(/(?:username|user\s*name|ftp\s*user|tài khoản|user)\s*[:=\t]\s*([^\s,\n\r]+)/i);
    if (userMatch) out.ftpUser = userMatch[1].trim();

    const passMatch = text.match(/(?:password|pass|mật khẩu)\s*[:=\t]\s*([^\s\n\r]+)/i);
    if (passMatch) out.ftpPass = passMatch[1].trim();

    const domMatch =
      text.match(/(?:domain|tên miền)\s*[:=\t]\s*(?:https?:\/\/)?([a-z0-9.-]+\.[a-z]{2,})/i) ||
      text.match(/Hosting cho tên miền\s+([a-z0-9.-]+\.[a-z]{2,})/i);
    if (domMatch) out.webDomain = domMatch[1].trim();

    const portMatch = text.match(/:(1111|2222|8443|2083)\b/);
    if (portMatch) out.daPort = portMatch[1];
    return out;
  }

  function renderSiteManagerForm() {
    const pane = getEl("fzSmFormPane");
    if (!pane) return;
    const key = state.smSelectedKey;

    if (key === "__root_demo__" || key === "__root_custom__") {
      pane.innerHTML = `
        <div class="fz-sm-banner">
          <span>${
            key === "__root_demo__"
              ? "Nhánh <b>Server Demo</b> tự động đồng bộ từ Cấu hình Server Demo của RBWStudio."
              : "Nhánh <b>Máy chủ của tôi</b> cho phép tạo nhiều cấp thư mục và lưu Host riêng, hoàn toàn tách biệt khỏi Server Demo."
          }</span>
        </div>
        <div style="padding:30px 14px;text-align:center;color:var(--text-3);font-size:12.5px">
          Chọn một Host ở cây bên trái để xem/chỉnh sửa, hoặc bấm <b>+ Thư mục</b> / <b>+ Thêm Host</b> để tạo mới.
        </div>
      `;
      return;
    }

    if (key.startsWith("demo:")) {
      const srv = state.demoServers.find((s) => s.id === key.slice(5));
      if (!srv) {
        pane.innerHTML = `<div class="fz-empty">Không tìm thấy Server Demo</div>`;
        return;
      }
      pane.innerHTML = `
        <div class="fz-sm-banner is-readonly">
          <span>☁ Đồng bộ tự động từ Cấu hình Server Demo (chỉ đọc)</span>
          <button type="button" class="fz-icon-btn" id="fzSmCloneThisDemo">Nhân bản để tùy chỉnh</button>
        </div>
        <div class="fz-sm-grid">
          <div class="fz-sm-field is-full"><label>Tên Server Demo</label><input value="${escHtml(srv.name)}" readonly /></div>
          <div class="fz-sm-field"><label>Host / IP FTP</label><input value="${escHtml(srv.ftpHost)}" readonly /></div>
          <div class="fz-sm-field"><label>FTP Port</label><input value="${escHtml(srv.ftpPort || 21)}" readonly /></div>
          <div class="fz-sm-field"><label>FTP Username</label><input value="${escHtml(srv.ftpUser)}" readonly /></div>
          <div class="fz-sm-field"><label>Web Domain</label><input value="${escHtml(srv.webDomain || "—")}" readonly /></div>
          <div class="fz-sm-field"><label>Remote Root</label><input value="${escHtml(srv.ftpRoot || "/")}" readonly /></div>
          <div class="fz-sm-field"><label>DirectAdmin Port</label><input value="${escHtml(srv.daPort || "—")}" readonly /></div>
        </div>
      `;
      getEl("fzSmCloneThisDemo")?.addEventListener("click", () => duplicateSelectedSiteManagerItem());
      return;
    }

    if (key.startsWith("custom:")) {
      const id = key.slice(7);
      const info = findCustomNodeInfo(state.customTree, id);
      if (!info) {
        pane.innerHTML = `<div class="fz-empty">Chọn một mục bên trái</div>`;
        return;
      }
      const node = info.node;
      const folderOptions = collectCustomFolders(state.customTree, node.nodeType === "folder" ? node.id : null);
      const curParentId = info.parentFolder ? info.parentFolder.id : "__root__";
      const parentSelectHtml = `
        <option value="__root__" ${curParentId === "__root__" ? "selected" : ""}>🗂 Máy chủ của tôi (Gốc)</option>
        ${folderOptions.map((f) => `<option value="${escHtml(f.id)}" ${curParentId === f.id ? "selected" : ""}>📁 ${escHtml(f.label)}</option>`).join("")}
      `;

      if (node.nodeType === "folder") {
        pane.innerHTML = `
          <div class="fz-sm-banner"><span>📁 Thư mục phân cấp kết nối</span></div>
          <div class="fz-sm-grid">
            <div class="fz-sm-field is-full"><label>Tên thư mục</label><input id="fzSmFolderName" value="${escHtml(node.name)}" /></div>
            <div class="fz-sm-field is-full"><label>Thuộc cấp thư mục cha</label><select id="fzSmParentSel">${parentSelectHtml}</select></div>
          </div>
        `;
        getEl("fzSmFolderName")?.addEventListener("input", (ev) => {
          node.name = ev.target.value;
          markSmDirty();
          renderSiteManagerTree();
        });
        getEl("fzSmParentSel")?.addEventListener("change", (ev) => moveCustomNodeToParent(node.id, ev.target.value));
        return;
      }

      const site = node.site || (node.site = {
        ftpHost: "",
        ftpPort: 21,
        ftpUser: "",
        ftpPass: "",
        ftpRoot: "/public_html",
        webDomain: "",
        daPort: "",
        tlsMode: "auto",
        note: "",
      });

      pane.innerHTML = `
        <div class="fz-sm-quickpaste">
          <div style="display:flex;align-items:center;justify-content:space-between">
            <span style="font-size:11px;font-weight:700;color:var(--primary-text)">⚡ Dán nhanh thông tin Hosting</span>
            <button type="button" class="fz-icon-btn" id="fzSmParsePasteBtn" style="height:22px">Phân tích &amp; Điền</button>
          </div>
          <textarea id="fzSmPasteArea" rows="2" placeholder="Dán email / thông tin Host name, Username, Password, Domain..." style="background:var(--surface);border:1px solid var(--border);border-radius:6px;padding:5px 8px;color:var(--text);font-size:11.5px;resize:vertical"></textarea>
        </div>

        <div class="fz-sm-grid">
          <div class="fz-sm-field"><label>Tên gợi nhớ Host</label><input id="fzSmSiteName" value="${escHtml(node.name)}" placeholder="VD: Hosting Khách ABC" /></div>
          <div class="fz-sm-field"><label>Thư mục cha (Cấp)</label><select id="fzSmParentSel">${parentSelectHtml}</select></div>

          <div class="fz-sm-field"><label>Host / IP (FTP)</label><input id="fzSmHost" value="${escHtml(site.ftpHost || "")}" placeholder="ftp.domain.com hoặc IP" /></div>
          <div class="fz-sm-field" style="display:grid;grid-template-columns:1fr 1fr;gap:8px">
            <div class="fz-sm-field"><label>Port</label><input type="number" id="fzSmPort" value="${escHtml(site.ftpPort || 21)}" /></div>
            <div class="fz-sm-field">
              <label>TLS</label>
              <select id="fzSmTls">
                <option value="auto" ${site.tlsMode === "auto" ? "selected" : ""}>Auto</option>
                <option value="explicit" ${site.tlsMode === "explicit" ? "selected" : ""}>FTPS</option>
                <option value="plain" ${site.tlsMode === "plain" ? "selected" : ""}>Plain</option>
              </select>
            </div>
          </div>

          <div class="fz-sm-field"><label>FTP Username</label><input id="fzSmUser" value="${escHtml(site.ftpUser || "")}" /></div>
          <div class="fz-sm-field">
            <label>FTP Password</label>
            <div class="fz-pass-wrap" style="width:100%">
              <input type="password" id="fzSmPass" value="${escHtml(site.ftpPass || "")}" style="width:100%" />
              <button type="button" class="fz-pass-eye" id="fzSmTogglePassBtn" title="Hiện / Ẩn">👁</button>
            </div>
          </div>

          <div class="fz-sm-field"><label>Thư mục gốc (Remote Root)</label><input id="fzSmRoot" value="${escHtml(site.ftpRoot || "/")}" placeholder="/public_html hoặc /" /></div>
          <div class="fz-sm-field"><label>Web Domain (để tải Full SQL + Source)</label><input id="fzSmDomain" value="${escHtml(site.webDomain || "")}" placeholder="domain.com" /></div>

          <div class="fz-sm-field"><label>DirectAdmin Port (nếu có)</label><input id="fzSmDaPort" value="${escHtml(site.daPort || "")}" placeholder="1111 hoặc 2222 (bỏ trống nếu FTP thuần)" /></div>
          <div class="fz-sm-field"><label>Ghi chú</label><input id="fzSmNote" value="${escHtml(site.note || "")}" placeholder="Ghi chú server..." /></div>
        </div>
      `;

      getEl("fzSmSiteName")?.addEventListener("input", (ev) => {
        node.name = ev.target.value;
        markSmDirty();
        renderSiteManagerTree();
      });
      getEl("fzSmParentSel")?.addEventListener("change", (ev) => moveCustomNodeToParent(node.id, ev.target.value));
      getEl("fzSmHost")?.addEventListener("input", (ev) => { site.ftpHost = ev.target.value.trim(); markSmDirty(); });
      getEl("fzSmPort")?.addEventListener("input", (ev) => { site.ftpPort = parseInt(ev.target.value, 10) || 21; markSmDirty(); });
      getEl("fzSmTls")?.addEventListener("change", (ev) => { site.tlsMode = ev.target.value; markSmDirty(); });
      getEl("fzSmUser")?.addEventListener("input", (ev) => { site.ftpUser = ev.target.value.trim(); markSmDirty(); });
      getEl("fzSmPass")?.addEventListener("input", (ev) => { site.ftpPass = ev.target.value; markSmDirty(); });
      getEl("fzSmRoot")?.addEventListener("input", (ev) => { site.ftpRoot = ev.target.value.trim() || "/"; markSmDirty(); });
      getEl("fzSmDomain")?.addEventListener("input", (ev) => { site.webDomain = ev.target.value.trim(); markSmDirty(); });
      getEl("fzSmDaPort")?.addEventListener("input", (ev) => { site.daPort = ev.target.value.trim(); markSmDirty(); });
      getEl("fzSmNote")?.addEventListener("input", (ev) => { site.note = ev.target.value; markSmDirty(); });

      getEl("fzSmTogglePassBtn")?.addEventListener("click", () => {
        const inp = getEl("fzSmPass");
        if (inp) inp.type = inp.type === "password" ? "text" : "password";
      });

      getEl("fzSmParsePasteBtn")?.addEventListener("click", () => {
        const parsed = parseQuickHostingText(getEl("fzSmPasteArea")?.value || "");
        if (parsed.ftpHost) site.ftpHost = parsed.ftpHost;
        if (parsed.ftpUser) site.ftpUser = parsed.ftpUser;
        if (parsed.ftpPass) site.ftpPass = parsed.ftpPass;
        if (parsed.webDomain) {
          site.webDomain = parsed.webDomain;
          if (!site.ftpRoot || site.ftpRoot === "/" || site.ftpRoot === "/public_html") {
            site.ftpRoot = `/domains/${parsed.webDomain}/public_html`;
          }
          if (!node.name || node.name.startsWith("Host mới")) {
            node.name = parsed.webDomain;
          }
        }
        if (parsed.daPort) site.daPort = parsed.daPort;
        markSmDirty();
        renderSiteManagerTree();
        renderSiteManagerForm();
        showToast("Đã phân tích & điền thông tin Host", "success");
      });
    }
  }

  function markSmDirty() {
    state.smDirty = true;
    const hint = getEl("fzSmDirtyHint");
    if (hint) hint.textContent = "Có thay đổi chưa lưu — nhấn Lưu danh sách để ghi lại";
  }

  function getTargetContainerArrayForInsert() {
    if (state.smSelectedKey.startsWith("custom:")) {
      const info = findCustomNodeInfo(state.customTree, state.smSelectedKey.slice(7));
      if (info) {
        if (info.node.nodeType === "folder") {
          info.node.children = info.node.children || [];
          state.smCollapsed.delete(`custom:${info.node.id}`);
          return info.node.children;
        }
        return info.parentArray;
      }
    }
    state.smCollapsed.delete("__root_custom__");
    return state.customTree;
  }

  function createCustomFolder() {
    const arr = getTargetContainerArrayForInsert();
    const newFolder = {
      id: genId("fld"),
      nodeType: "folder",
      name: "Thư mục mới",
      children: [],
    };
    arr.push(newFolder);
    state.smSelectedKey = `custom:${newFolder.id}`;
    markSmDirty();
    renderSiteManagerTree();
    renderSiteManagerForm();
  }

  function createCustomSite() {
    const arr = getTargetContainerArrayForInsert();
    const newSite = {
      id: genId("site"),
      nodeType: "site",
      name: "Host mới",
      site: {
        ftpHost: "",
        ftpPort: 21,
        ftpUser: "",
        ftpPass: "",
        ftpRoot: "/public_html",
        webDomain: "",
        daPort: "",
        tlsMode: "auto",
        note: "",
      },
    };
    arr.push(newSite);
    state.smSelectedKey = `custom:${newSite.id}`;
    markSmDirty();
    renderSiteManagerTree();
    renderSiteManagerForm();
  }

  function duplicateSelectedSiteManagerItem() {
    const srv = resolveServerInputByKey(state.smSelectedKey);
    if (!srv) {
      showToast("Hãy chọn một Host để nhân bản!", "info");
      return;
    }
    state.smCollapsed.delete("__root_custom__");
    const cloned = {
      id: genId("site"),
      nodeType: "site",
      name: `${srv.name || srv.ftpHost} (Bản sao)`,
      site: {
        ftpHost: srv.ftpHost || "",
        ftpPort: srv.ftpPort || 21,
        ftpUser: srv.ftpUser || "",
        ftpPass: srv.ftpPass || "",
        ftpRoot: srv.ftpRoot || "/",
        webDomain: srv.webDomain || "",
        daPort: srv.daPort || "",
        tlsMode: srv.tlsMode || "auto",
        note: srv.note || "",
      },
    };
    state.customTree.push(cloned);
    state.smSelectedKey = `custom:${cloned.id}`;
    markSmDirty();
    renderSiteManagerTree();
    renderSiteManagerForm();
  }

  function moveCustomNodeToParent(nodeId, targetFolderId) {
    const info = findCustomNodeInfo(state.customTree, nodeId);
    if (!info) return;
    const [removed] = info.parentArray.splice(info.index, 1);
    if (targetFolderId === "__root__") {
      state.customTree.push(removed);
    } else {
      const targetInfo = findCustomNodeInfo(state.customTree, targetFolderId);
      if (targetInfo && targetInfo.node.nodeType === "folder") {
        targetInfo.node.children = targetInfo.node.children || [];
        targetInfo.node.children.push(removed);
        state.smCollapsed.delete(`custom:${targetFolderId}`);
      } else {
        state.customTree.push(removed);
      }
    }
    markSmDirty();
    renderSiteManagerTree();
    renderSiteManagerForm();
  }

  async function deleteSelectedSiteManagerItem() {
    if (!state.smSelectedKey.startsWith("custom:")) return;
    const info = findCustomNodeInfo(state.customTree, state.smSelectedKey.slice(7));
    if (!info) return;
    const ok = await askInAppConfirm(
      "Xóa mục trong Quản lý Host",
      `Bạn có chắc muốn xóa "${info.node.name}" khỏi danh sách Host riêng?`,
      [info.node.nodeType === "folder" ? `📁 ${info.node.name} (cùng các mục bên trong)` : `🖥 ${info.node.name}`],
    );
    if (!ok) return;
    info.parentArray.splice(info.index, 1);
    state.smSelectedKey = "__root_custom__";
    markSmDirty();
    await saveCustomSitesToDisk();
    renderSiteManagerTree();
    renderSiteManagerForm();
  }

  async function connectFromSiteManager(explicitKey = null) {
    try {
      if (state.smDirty) await saveCustomSitesToDisk();
    } catch (e) {
      showToast(`Lỗi lưu danh sách Host: ${e}`, "error");
      return;
    }
    const targetKey = explicitKey || state.smSelectedKey;
    const srv = resolveServerInputByKey(targetKey);
    if (!srv) {
      showToast("Hãy chọn một Host hợp lệ để kết nối!", "info");
      return;
    }
    state.selectedQuickSiteKey = targetKey;
    localStorage.setItem(LS_SELECTED_SITE, targetKey);
    renderQuickSiteSelect();
    getEl("fzModalSiteManager")?.classList.remove("open");
    await connectRemote(srv);
  }

  function isNetworkOrConnError(err) {
    const low = String(err || "").toLowerCase();
    return /(timeout|timed out|connection|reset|refused|eof|broken pipe|socket|stream|421|425|426|530|tls|passive|ftp|mất kết nối|không kết nối|bị chặn|permission denied|550|553)/.test(
      low
    );
  }

  function reportRemoteConnIssue(sourceLabel, errMsg, isHardConnError = false) {
    const msg = String(errMsg || "Lỗi không xác định").trim();
    const now = new Date();
    const pad = (n) => String(n).padStart(2, "0");
    state.lastConnErrorAt = `${pad(now.getHours())}:${pad(now.getMinutes())}:${pad(now.getSeconds())}`;
    state.lastConnError = `[${sourceLabel}] ${msg}`;
    state.lastConnIssueType = isHardConnError ? "error" : "warn";
    updateConnectionUi();
  }

  function clearRemoteConnIssue() {
    if (!state.lastConnError) return;
    state.lastConnError = "";
    state.lastConnErrorAt = "";
    state.lastConnIssueType = "";
    updateConnectionUi();
  }

  // ---------- Connection & Panes ----------
  function updateConnectionUi() {
    const badge = getEl("fzEngineBadge");
    const txt = getEl("fzEngineText");
    const btnConn = getEl("fzBtnConnect");
    const btnDisc = getEl("fzBtnDisconnect");
    const rUp = getEl("fzRemoteUpBtn");
    const rMk = getEl("fzRemoteMkdirBtn");
    const rNf = getEl("fzRemoteNewFileBtn");
    const rRef = getEl("fzRemoteRefreshBtn");

    if (state.connected) {
      if (state.lastConnError) {
        const isHard = state.lastConnIssueType === "error";
        badge?.classList.remove("is-connected");
        badge?.classList.toggle("is-error", isHard);
        badge?.classList.toggle("is-warn", !isHard);
        if (txt) txt.textContent = isHard ? "Mất kết nối" : "Có lỗi tải";
        if (badge) badge.title = `${state.lastConnError} (Bấm để xem chi tiết)`;
      } else {
        badge?.classList.add("is-connected");
        badge?.classList.remove("is-error", "is-warn");
        const tlsTag = state.isTls ? "TLS" : "FTP";
        if (txt) txt.textContent = "Đã kết nối";
        if (badge) {
          badge.title = `${state.activeServer?.name || "Host"} • ${state.engineLabel} • ${tlsTag} • Pool: ${state.poolIdle} (Bấm để xem chi tiết)`;
        }
      }
      if (btnConn) btnConn.textContent = "Kết nối lại";
      if (btnDisc) btnDisc.style.display = "inline-flex";
      if (rUp) rUp.disabled = false;
      if (rMk) rMk.disabled = false;
      if (rNf) rNf.disabled = false;
      if (rRef) rRef.disabled = false;
    } else if (state.lastConnError) {
      badge?.classList.remove("is-connected", "is-warn");
      badge?.classList.add("is-error");
      if (badge) badge.title = `Lỗi: ${state.lastConnError} (Bấm để xem chi tiết)`;
      if (txt) txt.textContent = "Lỗi kết nối";
      if (btnConn) btnConn.textContent = "Kết nối";
      if (btnDisc) btnDisc.style.display = "none";
      if (rUp) rUp.disabled = true;
      if (rMk) rMk.disabled = true;
      if (rNf) rNf.disabled = true;
      if (rRef) rRef.disabled = true;
    } else {
      badge?.classList.remove("is-connected", "is-error", "is-warn");
      if (badge) badge.title = "Bấm để kiểm tra trạng thái kết nối";
      if (txt) txt.textContent = "Chưa kết nối";
      if (btnConn) btnConn.textContent = "Kết nối";
      if (btnDisc) btnDisc.style.display = "none";
      if (rUp) rUp.disabled = true;
      if (rMk) rMk.disabled = true;
      if (rNf) rNf.disabled = true;
      if (rRef) rRef.disabled = true;
    }
    updateTransferButtons();
  }

  function updateTransferButtons() {
    const btnUp = getEl("fzBtnUploadSelected");
    const btnDown = getEl("fzBtnDownloadSelected");
    if (btnUp) btnUp.disabled = !state.connected || state.local.selected.size === 0;
    if (btnDown) btnDown.disabled = !state.connected || state.remote.selected.size === 0;
  }

  async function connectRemote(explicitServer = null) {
    const key = getEl("fzQuickSiteSelect")?.value || state.selectedQuickSiteKey;
    const srv = explicitServer || resolveServerInputByKey(key);
    if (!srv || !srv.ftpHost || !srv.ftpUser) {
      showToast("Chưa chọn Host hoặc thiếu Host/Username — mở Quản lý Host để kiểm tra!", "error");
      openSiteManagerModal();
      return;
    }
    const btn = getEl("fzBtnConnect");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "Đang kết nối...";
    }
    state.remote.navSeq++;
    try {
      const res = await fzInvoke("fz_connect", { server: srv });
      state.connected = true;
      state.lastConnError = "";
      state.activeServer = res.resolvedConfig || srv;
      state.serverKey = res.serverKey || "";
      state.engineLabel = res.engine || "FTP Pool";
      state.isTls = !!res.isTls;
      state.poolIdle = res.poolIdle || 1;
      state.remote.path = res.initialPath || "/";
      state.remote.entries = res.entries || [];
      state.remote.selected.clear();
      state.remote.lastClickedIdx = -1;
      getEl("fzRemotePathInput").value = state.remote.path;
      const homeChip = getEl("fzRemoteHomeChip");
      if (homeChip && state.activeServer?.ftpRoot) {
        homeChip.dataset.rpath = state.activeServer.ftpRoot;
        homeChip.textContent = state.activeServer.ftpRoot;
      }
      renderPaneBreadcrumbs("remote");
      applyFilterAndSort("remote");
      updateConnectionUi();
      showToast("Đã kết nối", "success");
    } catch (e) {
      state.connected = false;
      state.lastConnError = String(e || "Không thể kết nối tới Host");
      updateConnectionUi();
      showToast(`Kết nối thất bại: ${e}`, "error");
    } finally {
      if (btn) btn.disabled = false;
      updateConnectionUi();
    }
  }

  async function disconnectRemote() {
    state.remote.navSeq++;
    try {
      await fzInvoke("fz_disconnect", { serverKey: state.serverKey || null });
    } catch (_) {}
    state.connected = false;
    state.lastConnError = "";
    state.serverKey = "";
    state.activeServer = null;
    state.remote.entries = [];
    state.remote.filtered = [];
    state.remote.selected.clear();
    renderPaneTable("remote", true);
    updateConnectionUi();
    showToast("Đã ngắt kết nối máy chủ", "info");
  }

  function sortPaneEntries(entries, sortBy, sortAsc) {
    const dirFactor = sortAsc ? 1 : -1;
    return entries.slice().sort((a, b) => {
      if (a.isDir !== b.isDir) return b.isDir ? 1 : -1;
      if (sortBy === "size") return (a.size - b.size) * dirFactor;
      if (sortBy === "mtime") return (a.mtime - b.mtime) * dirFactor;
      return a.name.localeCompare(b.name, undefined, { sensitivity: "base" }) * dirFactor;
    });
  }

  function getRemoteParentPath(p) {
    const clean = String(p || "/").replace(/\/+$/, "") || "/";
    if (clean === "/") return "";
    const idx = clean.lastIndexOf("/");
    return idx <= 0 ? "/" : clean.slice(0, idx);
  }

  function getPaneParentPath(paneKey) {
    if (paneKey === "local") return state.local.parent || "";
    if (!state.connected) return "";
    return getRemoteParentPath(state.remote.path);
  }

  function normalizePathForCompare(paneKey, p) {
    if (!p) return "";
    if (paneKey === "local") {
      let s = String(p).replace(/\//g, "\\").trim().toLowerCase();
      if (!/^[a-z]:\\?$/.test(s)) {
        s = s.replace(/\\+$/, "");
      } else if (s.length === 2) {
        s += "\\";
      }
      return s;
    }
    let s = String(p).replace(/\/+/g, "/").trim();
    if (s !== "/") s = s.replace(/\/+$/, "");
    return s || "/";
  }

  function isInvalidMoveTarget(paneKey, targetDir, draggedItems) {
    if (!targetDir) return true;
    const sep = paneKey === "local" ? "\\" : "/";
    const targetNorm = normalizePathForCompare(paneKey, targetDir);
    for (const item of draggedItems || []) {
      const itemNorm = normalizePathForCompare(paneKey, item.path);
      if (targetNorm === itemNorm) return true;
      if (item.isDir) {
        const prefix = itemNorm.endsWith(sep) ? itemNorm : itemNorm + sep;
        if (targetNorm.startsWith(prefix)) return true;
      }
    }
    return false;
  }

  function cancelSpringTimer() {
    if (state.springTimer) {
      clearTimeout(state.springTimer.timerId);
      state.springTimer.targetEl?.classList.remove("is-spring-loading");
      state.springTimer = null;
    }
  }

  function clearAllDragHighlights() {
    cancelSpringTimer();
    document.querySelectorAll("#tab-filezilla .is-drop-target, #tab-filezilla .is-spring-loading").forEach((el) => {
      el.classList.remove("is-drop-target", "is-spring-loading");
    });
    getEl("fzPaneLocal")?.classList.remove("is-drop-active");
    getEl("fzPaneRemote")?.classList.remove("is-drop-active");
  }

  function endDragSession() {
    clearAllDragHighlights();
    document.body.classList.remove("fz-is-dragging");
    document.querySelectorAll("#tab-filezilla .fz-row.is-dragging").forEach((el) => {
      el.classList.remove("is-dragging");
    });
    const ghost = getEl("fzDragGhost");
    if (ghost) {
      ghost.style.display = "none";
      ghost.classList.remove("is-invalid");
      ghost.innerHTML = "";
    }
    state.dragSession = null;
  }

  function setDragGhostContent(items, actionText, isInvalid = false) {
    const ghost = getEl("fzDragGhost");
    if (!ghost) return;
    const count = items?.length || 0;
    const title =
      count === 1
        ? `${items[0].isDir ? "📁" : "📄"} ${items[0].name}`
        : `📦 ${count} mục đang kéo`;
    ghost.classList.toggle("is-invalid", !!isInvalid);
    ghost.innerHTML = `
      <div class="fz-drag-ghost-title">${escHtml(title)}</div>
      <div class="fz-drag-ghost-action">${escHtml(actionText || "")}</div>
    `;
    ghost.style.display = "flex";
  }

  function startSpringTimer(targetKey, targetEl, onFire) {
    if (state.springTimer && state.springTimer.targetKey === targetKey) {
      return;
    }
    cancelSpringTimer();
    if (targetEl) {
      targetEl.classList.remove("is-spring-loading");
      void targetEl.offsetWidth;
      targetEl.classList.add("is-spring-loading");
    }
    const timerId = setTimeout(() => {
      state.springTimer = null;
      targetEl?.classList.remove("is-spring-loading");
      onFire();
    }, 1000);
    state.springTimer = { timerId, targetKey, targetEl };
  }

  function getParentDirOf(paneKey, fullPath) {
    const p = String(fullPath || "").trim();
    if (!p) return "";
    if (paneKey === "remote") {
      return getRemoteParentPath(p) || "/";
    }
    const clean = p.replace(/[\\/]+$/, "");
    const idx = Math.max(clean.lastIndexOf("\\"), clean.lastIndexOf("/"));
    if (idx < 0) return "";
    const par = clean.slice(0, idx);
    if (/^[A-Za-z]:$/.test(par)) return par + "\\";
    return par || "\\";
  }

  function formatNowTime() {
    const d = new Date();
    const pad = (n) => String(n).padStart(2, "0");
    return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
  }

  function updateHistoryHeaderControls() {
    const badge = getEl("fzQBadgeHistory");
    if (badge) badge.textContent = String(state.history.length);
    const undoQuick = getEl("fzBtnUndoLastMove");
    if (undoQuick) {
      const latestUndo = state.history.find((h) => h.undoable && !h.undone);
      if (latestUndo) {
        undoQuick.style.display = "inline-flex";
        undoQuick.title = `Hoàn tác: ${latestUndo.label} "${latestUndo.name}"`;
      } else {
        undoQuick.style.display = "none";
      }
    }
  }

  function recordHistoryEntry({
    type = "move",
    pane = "local",
    label = "Di chuyển",
    name = "",
    fromDir = "",
    toDir = "",
    undoable = false,
    undoPayload = null,
  }) {
    state.history.unshift({
      id: ++state.historySeq,
      time: formatNowTime(),
      type,
      pane,
      label,
      name,
      fromDir,
      toDir,
      undoable: !!undoable,
      undone: false,
      undoPayload,
    });
    if (state.history.length > 120) {
      state.history.length = 120;
    }
    updateHistoryHeaderControls();
    if (state.queue.activeTab === "history") {
      renderQueueStatus(state.queue);
    }
  }

  async function undoHistoryItem(histId) {
    const entry = state.history.find((h) => h.id === histId);
    if (!entry || entry.undone || !entry.undoable || !entry.undoPayload) return;
    const pl = entry.undoPayload;
    try {
      if (entry.type === "move") {
        if (pl.pane === "local") {
          const res = await fzInvoke("fz_local_move", {
            sources: pl.movedPaths,
            destDir: pl.origDir,
          });
          if ((res?.moved || 0) === 0 && (res?.skipped || 0) === 0) {
            showToast("Không có mục nào được hoàn tác", "info");
            return;
          }
          await loadLocalDir(state.local.path);
        } else {
          if (!state.connected || !state.activeServer) {
            showToast("Hãy kết nối lại máy chủ để hoàn tác thao tác trên Host!", "error");
            return;
          }
          await fzInvoke("fz_remote_move", {
            server: state.activeServer || pl.server,
            sources: pl.movedPaths,
            destDir: pl.origDir,
          });
          await loadRemoteDir(state.remote.path, true);
        }
        entry.undone = true;
        showToast(`Đã hoàn tác: đưa "${entry.name}" về ${pl.origDir}`, "success");
      } else if (entry.type === "rename") {
        if (pl.pane === "local") {
          await fzInvoke("fz_local_rename", {
            fromPath: pl.currentPath,
            toPath: pl.origPath,
          });
          await loadLocalDir(state.local.path);
        } else {
          if (!state.connected || !state.activeServer) {
            showToast("Hãy kết nối lại máy chủ để hoàn tác đổi tên!", "error");
            return;
          }
          await fzInvoke("fz_remote_rename", {
            server: state.activeServer || pl.server,
            fromPath: pl.currentPath,
            toPath: pl.origPath,
          });
          await loadRemoteDir(state.remote.path, true);
        }
        entry.undone = true;
        showToast(`Đã hoàn tác đổi tên "${entry.name}"`, "success");
      }
    } catch (e) {
      showToast(`Không thể hoàn tác: ${e}`, "error");
    } finally {
      updateHistoryHeaderControls();
      if (state.queue.activeTab === "history") {
        renderQueueStatus(state.queue);
      }
    }
  }

  async function performSamePaneMove(paneKey, items, destDir) {
    if (!items?.length || !destDir) return;
    if (isInvalidMoveTarget(paneKey, destDir, items)) {
      showToast("Không thể di chuyển thư mục vào chính nó hoặc thư mục con!", "error");
      return;
    }
    const sources = items.map((i) => i.path);
    const origDir = getParentDirOf(paneKey, items[0].path);
    const movedPaths = items.map((i) =>
      paneKey === "local" ? joinLocalPath(destDir, i.name) : joinRemotePath(destDir, i.name)
    );
    const displayName =
      items.length === 1
        ? items[0].name
        : `${items.length} mục (${items.slice(0, 2).map((x) => x.name).join(", ")}${items.length > 2 ? "..." : ""})`;

    try {
      if (paneKey === "local") {
        const res = await fzInvoke("fz_local_move", { sources, destDir });
        if ((res?.moved || 0) > 0) {
          recordHistoryEntry({
            type: "move",
            pane: "local",
            label: "Di chuyển (Local)",
            name: displayName,
            fromDir: origDir,
            toDir: destDir,
            undoable: true,
            undoPayload: { pane: "local", movedPaths, origDir },
          });
          showToast(`Đã di chuyển ${res.moved} mục vào ${destDir}`, "success");
          await loadLocalDir(state.local.path);
        } else if ((res?.skipped || 0) > 0) {
          showToast("Mục đã nằm sẵn trong thư mục này", "info");
        }
      } else {
        if (!state.connected || !state.activeServer) return;
        const res = await fzInvoke("fz_remote_move", {
          server: state.activeServer,
          sources,
          destDir,
        });
        if ((res?.moved || 0) > 0) {
          recordHistoryEntry({
            type: "move",
            pane: "remote",
            label: "Di chuyển (Host)",
            name: displayName,
            fromDir: origDir,
            toDir: destDir,
            undoable: true,
            undoPayload: { pane: "remote", movedPaths, origDir, server: { ...state.activeServer } },
          });
          showToast(`Đã di chuyển ${res.moved} mục vào ${destDir}`, "success");
          await loadRemoteDir(state.remote.path, true);
        } else if ((res?.skipped || 0) > 0) {
          showToast("Mục đã nằm sẵn trong thư mục này", "info");
        }
      }
    } catch (e) {
      showToast(`Lỗi di chuyển: ${e}`, "error");
    }
  }

  async function handleDropOnTargetDir(targetPane, targetDir) {
    const session = state.dragSession;
    clearAllDragHighlights();
    if (!session || !session.items?.length || !targetDir) return;
    if (session.sourcePane === targetPane) {
      await performSamePaneMove(targetPane, session.items, targetDir);
    } else {
      const direction = session.sourcePane === "local" ? "upload" : "download";
      const customSources = session.items.map((i) => ({ path: i.path, isDir: !!i.isDir }));
      await queueTransfer(direction, customSources, targetDir);
    }
  }

  function setPaneDropOverlayText(paneEl, text) {
    const span = paneEl?.querySelector(".fz-pane-drop-overlay span");
    if (span) span.textContent = text;
  }

  function updatePointerDragHover(clientX, clientY) {
    const session = state.dragSession;
    if (!session) return;
    session.lastX = clientX;
    session.lastY = clientY;

    const ghost = getEl("fzDragGhost");
    if (ghost) {
      ghost.style.left = `${Math.min(window.innerWidth - 230, Math.max(8, clientX + 14))}px`;
      ghost.style.top = `${Math.min(window.innerHeight - 64, Math.max(8, clientY + 14))}px`;
    }

    const hit = document.elementFromPoint(clientX, clientY);
    const targetEl = hit?.closest("tr.fz-row-parent, tr.fz-row[data-is-dir='1'], button.fz-crumb-btn");
    if (targetEl && targetEl.dataset.pane && targetEl.dataset.dropDir) {
      const tPane = targetEl.dataset.pane;
      const tDir = targetEl.dataset.dropDir;
      const isSamePane = session.sourcePane === tPane;

      if (
        (tPane === "remote" && !state.connected) ||
        (isSamePane && isInvalidMoveTarget(tPane, tDir, session.items))
      ) {
        clearAllDragHighlights();
        session.currentDropTarget = null;
        setDragGhostContent(session.items, "Không thể thả vào đây", true);
        return;
      }

      getEl("fzPaneLocal")?.classList.remove("is-drop-active");
      getEl("fzPaneRemote")?.classList.remove("is-drop-active");
      document.querySelectorAll("#tab-filezilla .is-drop-target").forEach((node) => {
        if (node !== targetEl) node.classList.remove("is-drop-target", "is-spring-loading");
      });
      targetEl.classList.add("is-drop-target");
      session.currentDropTarget = { pane: tPane, dir: tDir };

      const isParent = targetEl.classList.contains("fz-row-parent");
      if (!isParent) {
        session.blockParentSpringUntilMove = false;
      } else if (session.blockParentSpringUntilMove) {
        const movedSinceOpen = Math.hypot(
          clientX - (session.openedAtX || 0),
          clientY - (session.openedAtY || 0)
        );
        if (movedSinceOpen < 12) {
          cancelSpringTimer();
          targetEl.classList.add("is-drop-target");
          session.currentDropTarget = { pane: tPane, dir: tDir };
          setDragGhostContent(session.items, "Thả để đưa lên thư mục cha", false);
          return;
        }
        session.blockParentSpringUntilMove = false;
      }

      const name = targetEl.dataset.dropName || tDir;
      const actionText = isParent
        ? isSamePane
          ? "Thả để đưa lên thư mục cha • Giữ 1s để lùi"
          : `${tPane === "remote" ? "⬆ Upload" : "⬇ Tải về"} thư mục cha • Giữ 1s để lùi`
        : isSamePane
          ? `Di chuyển vào "${name}" • Giữ 1s để mở`
          : `${tPane === "remote" ? "⬆ Upload vào" : "⬇ Tải về"} "${name}"`;
      setDragGhostContent(session.items, actionText, false);

      startSpringTimer(`${tPane}:${tDir}`, targetEl, async () => {
        if (!state.dragSession) return;
        const snapX = state.dragSession.lastX;
        const snapY = state.dragSession.lastY;
        if (tPane === "local") await loadLocalDir(tDir);
        else if (state.connected) await loadRemoteDir(tDir, false);
        if (!state.dragSession) return;
        if (isParent) {
          updatePointerDragHover(snapX, snapY);
        } else {
          // Do not bounce straight back via the newly rendered ".." row right after opening a subfolder
          state.dragSession.blockParentSpringUntilMove = true;
          state.dragSession.openedAtX = snapX;
          state.dragSession.openedAtY = snapY;
          state.dragSession.currentDropTarget = null;
          clearAllDragHighlights();
        }
      });
      return;
    }

    const paneEl = hit?.closest("#fzPaneLocal, #fzPaneRemote");
    cancelSpringTimer();
    document.querySelectorAll("#tab-filezilla .is-drop-target").forEach((node) => {
      node.classList.remove("is-drop-target", "is-spring-loading");
    });

    if (paneEl) {
      const tPane = paneEl.id === "fzPaneLocal" ? "local" : "remote";
      const otherPaneEl = getEl(tPane === "local" ? "fzPaneRemote" : "fzPaneLocal");
      otherPaneEl?.classList.remove("is-drop-active");

      if (tPane === "remote" && !state.connected) {
        paneEl.classList.remove("is-drop-active");
        session.currentDropTarget = null;
        setDragGhostContent(session.items, "Host chưa kết nối", true);
        return;
      }

      const isSamePane = session.sourcePane === tPane;
      if (isSamePane) {
        const curNorm = normalizePathForCompare(tPane, state[tPane].path);
        const originNorm = normalizePathForCompare(tPane, session.originDir);
        if (curNorm !== originNorm && !isInvalidMoveTarget(tPane, state[tPane].path, session.items)) {
          setPaneDropOverlayText(paneEl, "📂 Thả vào đây để di chuyển vào thư mục này");
          paneEl.classList.add("is-drop-active");
          session.currentDropTarget = { pane: tPane, dir: state[tPane].path };
          setDragGhostContent(session.items, "Di chuyển vào thư mục hiện tại", false);
        } else {
          paneEl.classList.remove("is-drop-active");
          session.currentDropTarget = null;
          setDragGhostContent(session.items, "Kéo vào thư mục hoặc giữ 1s trên .. để lùi", false);
        }
      } else {
        setPaneDropOverlayText(
          paneEl,
          tPane === "remote" ? "⬆ Thả vào đây để Upload lên Host" : "⬇ Thả vào đây để Download về Local"
        );
        paneEl.classList.add("is-drop-active");
        session.currentDropTarget = { pane: tPane, dir: state[tPane].path };
        setDragGhostContent(
          session.items,
          tPane === "remote" ? "⬆ Thả để Upload lên Host" : "⬇ Thả để Download về Local",
          false
        );
      }
      return;
    }

    clearAllDragHighlights();
    session.currentDropTarget = null;
    setDragGhostContent(session.items, "Thả ra ngoài để hủy", false);
  }

  function beginPointerDragCandidate(paneKey, idx, entry, tr, ev) {
    if (ev.button !== 0) return;
    const startX = ev.clientX;
    const startY = ev.clientY;
    let started = false;

    const cleanup = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
    };

    const onMove = (me) => {
      if (!started) {
        if (Math.hypot(me.clientX - startX, me.clientY - startY) < 6) return;
        started = true;
        const pState = state[paneKey];
        if (!pState.selected.has(entry.path)) {
          pState.selected.clear();
          pState.selected.add(entry.path);
          pState.lastClickedIdx = idx;
          syncSelectionDom(paneKey);
        }
        const draggedItems = getSelectedItems(paneKey).map((e) => ({
          path: e.path,
          name: e.name,
          isDir: !!e.isDir,
        }));
        if (draggedItems.length === 0) {
          cleanup();
          return;
        }
        state.dragSession = {
          sourcePane: paneKey,
          originDir: pState.path,
          items: draggedItems,
          lastX: me.clientX,
          lastY: me.clientY,
          currentDropTarget: null,
        };
        document.body.classList.add("fz-is-dragging");
        const tbody = getEl(paneKey === "local" ? "fzLocalTbody" : "fzRemoteTbody");
        tbody?.querySelectorAll("tr.fz-row").forEach((row) => {
          if (pState.selected.has(row.dataset.path)) row.classList.add("is-dragging");
        });
      }
      updatePointerDragHover(me.clientX, me.clientY);
    };

    const onUp = () => {
      cleanup();
      if (!started) return;
      state.suppressClickUntil = Date.now() + 250;
      const dropTarget = state.dragSession?.currentDropTarget;
      if (dropTarget) {
        handleDropOnTargetDir(dropTarget.pane, dropTarget.dir);
      }
      endDragSession();
    };

    const onKeyDown = (ke) => {
      if (ke.key === "Escape") {
        cleanup();
        if (started) endDragSession();
      }
    };

    const onBlur = () => {
      cleanup();
      if (started) endDragSession();
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
  }

  function renderPaneBreadcrumbs(paneKey) {
    const el = getEl(paneKey === "local" ? "fzLocalBreadcrumb" : "fzRemoteBreadcrumb");
    if (!el) return;
    const p = state[paneKey].path || "";
    el.innerHTML = "";
    if (!p) return;

    if (paneKey === "local") {
      const normalized = p.replace(/\\/g, "/");
      const parts = normalized.split("/").filter((s, idx) => idx === 0 || s !== "");
      let acc = "";
      parts.forEach((seg, idx) => {
        if (idx === 0 && /^[A-Za-z]:$/.test(seg)) acc = seg + "\\";
        else if (idx === 0 && normalized.startsWith("/")) acc = "/";
        else acc = joinLocalPath(acc, seg);
        const snap = acc;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "fz-crumb-btn";
        btn.textContent = seg || "/";
        btn.dataset.pane = "local";
        btn.dataset.dropDir = snap;
        btn.dataset.dropName = seg || "/";
        btn.onclick = () => loadLocalDir(snap);
        el.appendChild(btn);
        if (idx < parts.length - 1) {
          const sep = document.createElement("span");
          sep.textContent = "/";
          el.appendChild(sep);
        }
      });
    } else {
      const segs = p.split("/").filter(Boolean);
      const rootBtn = document.createElement("button");
      rootBtn.type = "button";
      rootBtn.className = "fz-crumb-btn";
      rootBtn.textContent = "/";
      rootBtn.dataset.pane = "remote";
      rootBtn.dataset.dropDir = "/";
      rootBtn.dataset.dropName = "/";
      rootBtn.onclick = () => loadRemoteDir("/", false);
      el.appendChild(rootBtn);
      let acc = "";
      segs.forEach((seg) => {
        acc += "/" + seg;
        const snap = acc;
        const sep = document.createElement("span");
        sep.textContent = "/";
        el.appendChild(sep);
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "fz-crumb-btn";
        btn.textContent = seg;
        btn.dataset.pane = "remote";
        btn.dataset.dropDir = snap;
        btn.dataset.dropName = seg;
        btn.onclick = () => loadRemoteDir(snap, false);
        el.appendChild(btn);
      });
    }
  }

  function applyFilterAndSort(paneKey, renderOpts = null) {
    const pState = state[paneKey];
    const q = (pState.filter || "").trim().toLowerCase();
    const base = q ? pState.entries.filter((e) => e.name.toLowerCase().includes(q)) : pState.entries;
    pState.filtered = sortPaneEntries(base, pState.sortBy, pState.sortAsc);
    renderPaneTable(paneKey, true, renderOpts);
  }

  function renderPaneTable(paneKey, reset, renderOpts = null) {
    const pState = state[paneKey];
    const tbody = getEl(paneKey === "local" ? "fzLocalTbody" : "fzRemoteTbody");
    const emptyEl = getEl(paneKey === "local" ? "fzLocalEmpty" : "fzRemoteEmpty");
    const wrap = getEl(paneKey === "local" ? "fzLocalTableWrap" : "fzRemoteTableWrap");
    if (!tbody || !emptyEl) return;

    if (reset) {
      cancelSpringTimer();
      tbody.innerHTML = "";
      pState.renderedCount = 0;
      if (wrap && typeof renderOpts?.preserveScroll !== "number") wrap.scrollTop = 0;

      // Top ".." parent directory row (click once to navigate back; drag-hold 1s to auto-back while keeping drag active)
      const parentPath = getPaneParentPath(paneKey);
      if (parentPath) {
        const trParent = document.createElement("tr");
        trParent.className = "fz-row fz-row-parent";
        trParent.dataset.isParent = "1";
        trParent.dataset.pane = paneKey;
        trParent.dataset.dropDir = parentPath;
        trParent.dataset.path = parentPath;
        trParent.dataset.isDir = "1";
        const upCell = `
          <td><div class="fz-cell-name">
            <svg class="fz-ic-up" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><polyline points="9 14 4 9 9 4"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/></svg>
            <strong>..</strong>
            <span class="fz-parent-hint">Thư mục cha</span>
          </div></td>
        `;
        if (paneKey === "local") {
          trParent.innerHTML = upCell + `<td class="fz-td-size">—</td><td class="fz-td-mtime"></td>`;
        } else {
          trParent.innerHTML = upCell + `<td class="fz-td-size">—</td><td class="fz-td-perms"></td><td class="fz-td-mtime"></td>`;
        }
        trParent.addEventListener("click", () => {
          if (Date.now() < state.suppressClickUntil) return;
          cancelSpringTimer();
          if (paneKey === "local") loadLocalDir(parentPath);
          else if (state.connected) loadRemoteDir(parentPath, false);
        });
        tbody.appendChild(trParent);
      }
    }

    if (pState.filtered.length === 0) {
      emptyEl.style.display = "block";
      if (paneKey === "remote" && !state.connected) {
        emptyEl.innerHTML = `Chọn Host ở thanh trên (hoặc mở <b>Quản lý Host</b>) và nhấn <b>Kết nối</b>`;
      } else {
        emptyEl.textContent = "Thư mục trống";
      }
      updatePaneFooter(paneKey);
      return;
    }
    emptyEl.style.display = "none";

    const start = pState.renderedCount;
    const batchSize = reset ? Math.max(PAGE_BATCH_SIZE, renderOpts?.minRenderCount || 0) : PAGE_BATCH_SIZE;
    const end = Math.min(pState.filtered.length, start + batchSize);
    if (start >= end) {
      if (reset && wrap && typeof renderOpts?.preserveScroll === "number") {
        wrap.scrollTop = renderOpts.preserveScroll;
      }
      updatePaneFooter(paneKey);
      return;
    }

    const frag = document.createDocumentFragment();
    for (let i = start; i < end; i++) {
      const entry = pState.filtered[i];
      const tr = document.createElement("tr");
      const isRowDragged = !!state.dragSession && state.dragSession.sourcePane === paneKey && pState.selected.has(entry.path);
      tr.className =
        "fz-row" +
        (pState.selected.has(entry.path) ? " is-selected" : "") +
        (isRowDragged ? " is-dragging" : "");
      tr.dataset.idx = String(i);
      tr.dataset.pane = paneKey;
      tr.dataset.path = entry.path;
      tr.dataset.isDir = entry.isDir ? "1" : "0";
      if (entry.isDir) {
        tr.dataset.dropDir = entry.path;
        tr.dataset.dropName = entry.name;
      }

      if (paneKey === "local") {
        tr.innerHTML = `
          <td><div class="fz-cell-name">${getEntryIconSvg(entry)}<span title="${escHtml(entry.name)}">${escHtml(entry.name)}</span></div></td>
          <td class="fz-td-size">${entry.isDir ? "—" : formatBytes(entry.size)}</td>
          <td class="fz-td-mtime">${formatMtime(entry.mtime)}</td>
        `;
      } else {
        tr.innerHTML = `
          <td><div class="fz-cell-name">${getEntryIconSvg(entry)}<span title="${escHtml(entry.name)}">${escHtml(entry.name)}</span></div></td>
          <td class="fz-td-size">${entry.isDir ? "—" : formatBytes(entry.size)}</td>
          <td class="fz-td-perms">${escHtml(entry.perms || "")}</td>
          <td class="fz-td-mtime">${formatMtime(entry.mtime)}</td>
        `;
      }

      tr.addEventListener("mousedown", (ev) => beginPointerDragCandidate(paneKey, i, entry, tr, ev));
      tr.addEventListener("click", (ev) => onRowClick(paneKey, i, entry, ev));
      tr.addEventListener("dblclick", () => onRowDoubleClick(paneKey, entry));
      tr.addEventListener("contextmenu", (ev) => onRowContextMenu(paneKey, i, entry, ev));
      frag.appendChild(tr);
    }
    tbody.appendChild(frag);
    pState.renderedCount = end;
    if (reset && wrap && typeof renderOpts?.preserveScroll === "number") {
      wrap.scrollTop = renderOpts.preserveScroll;
    }
    updatePaneFooter(paneKey);
  }

  function syncSelectionDom(paneKey) {
    const pState = state[paneKey];
    const tbody = getEl(paneKey === "local" ? "fzLocalTbody" : "fzRemoteTbody");
    if (!tbody) return;
    tbody.querySelectorAll("tr.fz-row").forEach((tr) => {
      tr.classList.toggle("is-selected", pState.selected.has(tr.dataset.path));
    });
    updatePaneFooter(paneKey);
    updateTransferButtons();
  }

  function updatePaneFooter(paneKey) {
    const pState = state[paneKey];
    const countEl = getEl(paneKey === "local" ? "fzLocalCountText" : "fzRemoteCountText");
    const selEl = getEl(paneKey === "local" ? "fzLocalSelText" : "fzRemoteSelText");
    if (countEl) {
      const dirs = pState.filtered.filter((e) => e.isDir).length;
      const files = pState.filtered.length - dirs;
      countEl.textContent = `${dirs} thư mục, ${files} tệp`;
    }
    if (selEl) {
      if (paneKey === "remote" && !state.connected) {
        selEl.textContent = "Chưa kết nối";
      } else if (pState.selected.size === 0) {
        selEl.textContent = "Chưa chọn";
      } else {
        let totalSelBytes = 0;
        for (const e of pState.entries) {
          if (pState.selected.has(e.path) && !e.isDir) totalSelBytes += e.size;
        }
        selEl.textContent = `Đã chọn ${pState.selected.size} (${formatBytes(totalSelBytes)})`;
      }
    }
  }

  function onRowClick(paneKey, idx, entry, ev) {
    if (Date.now() < state.suppressClickUntil) return;
    cancelSpringTimer();
    state.activePane = paneKey;
    const pState = state[paneKey];
    if (ev.shiftKey && pState.lastClickedIdx >= 0) {
      const a = Math.min(pState.lastClickedIdx, idx);
      const b = Math.max(pState.lastClickedIdx, idx);
      if (!ev.ctrlKey && !ev.metaKey) pState.selected.clear();
      for (let k = a; k <= b; k++) {
        if (pState.filtered[k]) pState.selected.add(pState.filtered[k].path);
      }
    } else if (ev.ctrlKey || ev.metaKey) {
      if (pState.selected.has(entry.path)) pState.selected.delete(entry.path);
      else pState.selected.add(entry.path);
      pState.lastClickedIdx = idx;
    } else {
      pState.selected.clear();
      pState.selected.add(entry.path);
      pState.lastClickedIdx = idx;
    }
    syncSelectionDom(paneKey);
  }

  function onRowDoubleClick(paneKey, entry) {
    cancelSpringTimer();
    if (entry.isDir) {
      if (paneKey === "local") loadLocalDir(entry.path);
      else loadRemoteDir(entry.path, false);
    } else {
      openFileSmart(paneKey, entry.path);
    }
  }

  async function loadLocalRoots() {
    try {
      const data = await fzInvoke("fz_local_roots");
      state.local.roots = data || { drives: [], bookmarks: [] };
      const wrap = getEl("fzLocalRoots");
      if (!wrap) return;
      wrap.innerHTML = "";
      const all = [...(state.local.roots.drives || []), ...(state.local.roots.bookmarks || [])];
      all.forEach((item) => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "fz-root-chip";
        btn.textContent = item.label;
        btn.title = item.path;
        btn.onclick = () => loadLocalDir(item.path);
        wrap.appendChild(btn);
      });
    } catch (e) {
      console.error("fz_local_roots error:", e);
    }
  }

  async function loadLocalDir(targetPath) {
    const seq = ++state.local.navSeq;
    const prevPath = state.local.path;
    const wrap = getEl("fzLocalTableWrap");
    const prevScroll = wrap ? wrap.scrollTop : 0;
    const prevRendered = state.local.renderedCount || 0;
    const prevSelected = new Set(state.local.selected);
    try {
      const res = await fzInvoke("fz_list_local", { path: targetPath || "" });
      if (seq !== state.local.navSeq) return;
      const nextPath = res.path || "";
      const sameDir = !!prevPath && normalizePathForCompare("local", prevPath) === normalizePathForCompare("local", nextPath);
      state.local.path = nextPath;
      state.local.parent = res.parent || "";
      state.local.entries = res.entries || [];
      state.local.selected.clear();
      if (sameDir && prevSelected.size > 0) {
        const entryPaths = new Set(state.local.entries.map((e) => e.path));
        for (const sp of prevSelected) {
          if (entryPaths.has(sp)) state.local.selected.add(sp);
        }
      } else {
        state.local.lastClickedIdx = -1;
      }
      const inp = getEl("fzLocalPathInput");
      if (inp) inp.value = state.local.path;
      renderPaneBreadcrumbs("local");
      applyFilterAndSort(
        "local",
        sameDir ? { preserveScroll: prevScroll, minRenderCount: prevRendered } : null,
      );
    } catch (e) {
      if (seq !== state.local.navSeq) return;
      showToast(`Lỗi mở thư mục Local: ${e}`, "error");
    }
  }

  async function loadRemoteDir(path, forceRefresh = false) {
    if (!state.connected || !state.activeServer) return;
    const seq = ++state.remote.navSeq;
    const prevPath = state.remote.path;
    const wrap = getEl("fzRemoteTableWrap");
    const prevScroll = wrap ? wrap.scrollTop : 0;
    const prevRendered = state.remote.renderedCount || 0;
    const prevSelected = new Set(state.remote.selected);
    try {
      const res = await fzInvoke("fz_list_remote", {
        server: state.activeServer,
        path: path || "/",
        forceRefresh: !!forceRefresh,
      });
      if (seq !== state.remote.navSeq) return;
      const nextPath = res.path || "/";
      const sameDir = !!prevPath && normalizePathForCompare("remote", prevPath) === normalizePathForCompare("remote", nextPath);
      state.remote.path = nextPath;
      state.remote.entries = res.entries || [];
      state.remote.selected.clear();
      if (sameDir && prevSelected.size > 0) {
        const entryPaths = new Set(state.remote.entries.map((e) => e.path));
        for (const sp of prevSelected) {
          if (entryPaths.has(sp)) state.remote.selected.add(sp);
        }
      } else {
        state.remote.lastClickedIdx = -1;
      }
      state.engineLabel = res.engine || state.engineLabel;
      state.poolIdle = res.poolIdle ?? state.poolIdle;
      getEl("fzRemotePathInput").value = state.remote.path;
      renderPaneBreadcrumbs("remote");
      applyFilterAndSort(
        "remote",
        sameDir ? { preserveScroll: prevScroll, minRenderCount: prevRendered } : null,
      );
      if (state.lastConnIssueType === "error") {
        clearRemoteConnIssue();
      } else {
        updateConnectionUi();
      }
    } catch (e) {
      if (isNetworkOrConnError(e)) {
        reportRemoteConnIssue("Đọc thư mục Host", e, true);
      }
      showToast(`Lỗi đọc thư mục host: ${e}`, "error");
    }
  }

  function getSelectedItems(paneKey) {
    const pState = state[paneKey];
    return pState.entries.filter((e) => pState.selected.has(e.path));
  }

  function openConnDiagModal() {
    const key = getEl("fzQuickSiteSelect")?.value || state.selectedQuickSiteKey;
    const srv = state.connected && state.activeServer ? state.activeServer : resolveServerInputByKey(key);
    const modal = getEl("fzModalConnDiag");
    const sumEl = getEl("fzDiagHostSummary");
    const errEl = getEl("fzDiagLastErrBox");
    const listEl = getEl("fzDiagStepsList");
    const hintEl = getEl("fzDiagOverallHint");
    const dotEl = getEl("fzDiagHeaderDot");
    if (!modal || !sumEl || !listEl) return;

    if (dotEl) {
      dotEl.style.background = state.connected
        ? "var(--success)"
        : state.lastConnError
          ? "var(--danger)"
          : "var(--text-3)";
    }

    if (!srv || !srv.ftpHost) {
      sumEl.innerHTML = `<b>Chưa chọn Host nào</b><div style="color:var(--text-3)">Hãy chọn một Host ở thanh trên hoặc thêm mới trong Quản lý Host.</div>`;
      if (errEl) errEl.style.display = "none";
      listEl.innerHTML = "";
      if (hintEl) hintEl.textContent = "";
      modal.classList.add("open");
      return;
    }

    sumEl.innerHTML = `
      <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
        <b>${escHtml(srv.name || srv.ftpHost)}</b>
        <span style="font-size:11px;font-weight:700;color:${state.connected ? "var(--success-text)" : state.lastConnError ? "var(--danger-text)" : "var(--text-3)"}">
          ${state.connected ? "● Đang kết nối" : state.lastConnError ? "● Lỗi kết nối" : "○ Chưa kết nối"}
        </span>
      </div>
      <div style="color:var(--text-2);font-family:ui-monospace,Consolas,monospace;font-size:11px;margin-top:4px">
        ${escHtml(srv.ftpUser || "")}@${escHtml(srv.ftpHost)}:${srv.ftpPort || 21} • TLS: ${escHtml(srv.tlsMode || "auto")} • Root: ${escHtml(srv.ftpRoot || "/")}
      </div>
    `;

    if (errEl) {
      if (state.lastConnError) {
        errEl.style.display = "block";
        const timeTag = state.lastConnErrorAt ? ` (${escHtml(state.lastConnErrorAt)})` : "";
        errEl.innerHTML = `<b>Sự cố gần nhất${timeTag}:</b> ${escHtml(state.lastConnError)}`;
      } else {
        errEl.style.display = "none";
      }
    }

    modal.classList.add("open");
    runConnDiagnostics(srv);
  }

  async function runConnDiagnostics(explicitSrv = null) {
    const key = getEl("fzQuickSiteSelect")?.value || state.selectedQuickSiteKey;
    const srv = explicitSrv || (state.connected && state.activeServer ? state.activeServer : resolveServerInputByKey(key));
    const listEl = getEl("fzDiagStepsList");
    const hintEl = getEl("fzDiagOverallHint");
    const runBtn = getEl("fzDiagRunBtn");
    const dotEl = getEl("fzDiagHeaderDot");
    if (!srv || !srv.ftpHost || !listEl) return;

    if (runBtn) {
      runBtn.disabled = true;
      runBtn.textContent = "Đang kiểm tra...";
    }
    if (hintEl) hintEl.textContent = "Đang kiểm tra DNS, TCP, đăng nhập FTP và thư mục...";
    listEl.innerHTML = `<div style="padding:16px;text-align:center;color:var(--text-3);font-size:12px">Đang kiểm tra từng bước kết nối tới <b>${escHtml(srv.ftpHost)}</b>...</div>`;

    try {
      const res = await fzInvoke("fz_diagnose_connection", { server: srv });
      const steps = res?.steps || [];
      if (dotEl) {
        dotEl.style.background = res?.overallOk ? "var(--success)" : "var(--danger)";
      }
      if (hintEl) {
        hintEl.textContent = res?.summary || "";
        hintEl.style.color = res?.overallOk ? "var(--success-text)" : "var(--danger-text)";
      }
      listEl.innerHTML = steps
        .map((st) => {
          const isOk = st.status === "ok";
          const isWarn = st.status === "warn";
          const color = isOk ? "var(--success-text)" : isWarn ? "#d97706" : "var(--danger-text)";
          const bg = isOk
            ? "rgba(16,185,129,0.08)"
            : isWarn
              ? "rgba(245,158,11,0.08)"
              : "rgba(239,68,68,0.08)";
          const icon = isOk ? "✓" : isWarn ? "!" : "✕";
          return `
            <div style="border:1px solid var(--border);background:${bg};border-radius:8px;padding:8px 10px">
              <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                <span style="font-weight:700;font-size:12px;color:${color}">${icon} ${escHtml(st.name)}</span>
                <span style="font-size:11px;color:var(--text-3);font-family:ui-monospace,Consolas,monospace">${st.ms || 0} ms</span>
              </div>
              ${st.detail ? `<div style="font-size:11.5px;color:var(--text-2);margin-top:3px;word-break:break-word">${escHtml(st.detail)}</div>` : ""}
              ${st.hint ? `<div style="font-size:11px;color:${color};margin-top:3px;font-weight:600">Gợi ý: ${escHtml(st.hint)}</div>` : ""}
            </div>
          `;
        })
        .join("");
    } catch (e) {
      if (dotEl) dotEl.style.background = "var(--danger)";
      if (hintEl) {
        hintEl.textContent = "Kiểm tra gặp lỗi";
        hintEl.style.color = "var(--danger-text)";
      }
      listEl.innerHTML = `<div style="padding:12px;color:var(--danger-text);font-size:12px">Lỗi kiểm tra: ${escHtml(e)}</div>`;
    } finally {
      if (runBtn) {
        runBtn.disabled = false;
        runBtn.textContent = "Kiểm tra lại";
      }
    }
  }

  async function triggerDownloadFullProjectZip(remoteDirPath, cleanMode = false) {
    if (!state.connected || !state.activeServer) {
      showToast("Hãy kết nối máy chủ trước khi tải Source!", "error");
      return;
    }
    const modeLabel = cleanMode ? "Source + SQL rỗng" : "Full Source + SQL";
    const dlg = getDialog();
    let chosenDir = state.local.path || "";
    if (dlg?.open) {
      try {
        const picked = await dlg.open({
          directory: true,
          multiple: false,
          defaultPath: state.local.path || undefined,
          title: `Chọn thư mục lưu file ZIP ${modeLabel}`,
        });
        if (!picked) return; // user cancelled
        chosenDir = Array.isArray(picked) ? picked[0] : picked;
      } catch (e) {
        console.error("Dialog open error:", e);
      }
    } else {
      const typed = await askInAppPrompt({
        title: "Chọn thư mục lưu ZIP",
        subtitle: `Nhập đường dẫn thư mục lưu file ZIP ${modeLabel} trên máy:`,
        defaultValue: chosenDir,
        placeholder: "D:\\Backups",
        okText: "Lưu vào đây",
        icon: FZ_ICONS.folderOpen,
      });
      if (!typed || !typed.trim()) return;
      chosenDir = typed.trim();
    }

    if (!chosenDir) return;
    const drawer = getEl("fzQueueDrawer");
    if (drawer?.classList.contains("is-collapsed")) {
      drawer.classList.remove("is-collapsed");
      state.queue.collapsed = false;
    }

    showToast(
      cleanMode
        ? "Đang yêu cầu Host xuất SQL rỗng & đóng gói Source sạch (.zip)..."
        : "Đang yêu cầu Host xuất SQL & đóng gói Full Source (.zip)...",
      "info"
    );
    try {
      await fzInvoke("fz_download_full_project_zip", {
        server: state.activeServer,
        remoteDir: remoteDirPath,
        localDestDir: chosenDir,
        clean: !!cleanMode,
      });
    } catch (e) {
      showToast(`Không thể bắt đầu tải ${modeLabel}: ${e}`, "error");
    }
  }

  async function queueTransfer(direction, customSources = null, customDestDir = null) {
    if (!state.connected || !state.activeServer) {
      showToast("Hãy kết nối máy chủ trước khi truyền tải!", "error");
      return;
    }
    const sources =
      customSources ||
      getSelectedItems(direction === "upload" ? "local" : "remote").map((e) => ({
        path: e.path,
        isDir: !!e.isDir,
      }));
    if (sources.length === 0) {
      showToast("Chưa chọn file hoặc thư mục nào!", "error");
      return;
    }
    const destDir = customDestDir || (direction === "upload" ? state.remote.path : state.local.path);
    const conflictPolicy = getEl("fzConflictPolicy")?.value || "overwrite";
    const autoZip = !!getEl("fzChkAutoZip")?.checked;
    try {
      await fzInvoke("fz_enqueue_transfer", {
        req: {
          server: state.activeServer,
          direction,
          sources,
          destDir,
          conflictPolicy,
          autoZip,
        },
      });
      const drawer = getEl("fzQueueDrawer");
      if (drawer?.classList.contains("is-collapsed")) {
        drawer.classList.remove("is-collapsed");
        state.queue.collapsed = false;
      }
    } catch (e) {
      showToast(`Không thể xếp hàng truyền tải: ${e}`, "error");
    }
  }

  function setQueueTab(tabKey) {
    state.queue.activeTab = tabKey || "active";
    document.querySelectorAll("#fzQueueTabs .fz-queue-tab").forEach((btn) => {
      btn.classList.toggle("is-active", btn.dataset.qtab === state.queue.activeTab);
    });
    renderQueueStatus(state.queue);
  }

  function renderQueueStatus(q) {
    state.queue = { ...state.queue, ...q };
    const statsEl = getEl("fzQueueStatsText");
    const speedEl = getEl("fzQueueSpeedPill");
    const fillEl = getEl("fzQueueProgressFill");
    const btnCancel = getEl("fzBtnCancelAll");
    const btnRetry = getEl("fzBtnRetryFailed");
    const tbody = getEl("fzQueueTbody");
    const navBadge = getEl("fzQueueNavBadge");

    const jobs = q.jobs || [];
    const isActiveStatus = (st) => ["queued", "running", "zipping", "extracting"].includes(st);
    const isDoneStatus = (st) => ["completed", "skipped"].includes(st);
    const isFailedStatus = (st) => ["failed", "cancelled"].includes(st);

    const activeJobs = jobs.filter((j) => isActiveStatus(j.status));
    const doneJobs = jobs.filter((j) => isDoneStatus(j.status));
    const failedJobs = jobs.filter((j) => isFailedStatus(j.status));

    const activeCount = (q.active || 0) + (q.queued || 0);
    const doneCount = q.completed || 0;
    const failedTotal = (q.failed || 0) + (q.cancelled || 0);

    const bActive = getEl("fzQBadgeActive");
    const bDone = getEl("fzQBadgeDone");
    const bFailed = getEl("fzQBadgeFailed");
    if (bActive) bActive.textContent = String(activeCount);
    if (bDone) bDone.textContent = String(doneCount);
    if (bFailed) {
      bFailed.textContent = String(failedTotal);
      bFailed.classList.toggle("has-items", failedTotal > 0);
    }
    if (navBadge) {
      navBadge.hidden = activeCount === 0;
      navBadge.textContent = activeCount > 999 ? "999+" : String(activeCount);
      navBadge.title = activeCount > 0 ? `${activeCount} tác vụ đang chạy/chờ` : "";
    }

    if (statsEl) {
      statsEl.textContent = `Đang chạy: ${q.active || 0} • Chờ: ${q.queued || 0} • Xong: ${q.completed || 0}${q.failed ? ` • Lỗi: ${q.failed}` : ""}`;
    }
    if (speedEl) {
      if ((q.active || 0) > 0 && (q.speedBps || 0) > 0) {
        speedEl.style.display = "inline-block";
        speedEl.textContent = `${formatBytes(q.speedBps)}/s`;
      } else {
        speedEl.style.display = "none";
      }
    }
    if (fillEl) {
      const pct =
        q.totalBytes > 0
          ? Math.min(100, Math.round((q.transferredBytes / q.totalBytes) * 100))
          : q.active === 0 && q.total > 0
            ? 100
            : 0;
      fillEl.style.width = `${pct}%`;
    }
    if (btnCancel) btnCancel.style.display = activeCount > 0 ? "inline-flex" : "none";
    if (btnRetry) btnRetry.style.display = failedTotal > 0 ? "inline-flex" : "none";

    if (state.queue.prevActive > 0 && activeCount === 0) {
      if (state.connected) loadRemoteDir(state.remote.path, true);
      if (state.local.path) loadLocalDir(state.local.path);
    }
    state.queue.prevActive = activeCount;

    const failedNow = q.failed || 0;
    if (failedNow > (state.queue.prevFailed || 0)) {
      const latestErrJob = failedJobs.find((j) => j.status === "failed");
      if (latestErrJob) {
        const errMsg = latestErrJob.error || "Truyền tải thất bại";
        reportRemoteConnIssue(
          `Truyền tải: ${latestErrJob.name}`,
          errMsg,
          isNetworkOrConnError(errMsg)
        );
      }
    } else if (failedNow === 0 && state.lastConnError.startsWith("[Truyền tải:")) {
      clearRemoteConnIssue();
    }
    state.queue.prevFailed = failedNow;

    if (!tbody) return;
    updateHistoryHeaderControls();
    const curTab = state.queue.activeTab || "active";

    if (curTab === "history") {
      if (state.history.length === 0) {
        tbody.innerHTML = `<tr><td colspan="6" style="text-align:center;color:var(--text-3);padding:18px">Chưa có lịch sử di chuyển / thao tác tệp nào</td></tr>`;
        return;
      }
      tbody.innerHTML = state.history
        .map((h) => {
          const pathText =
            h.fromDir && h.toDir
              ? `${h.fromDir} → ${h.toDir}`
              : h.toDir || h.fromDir || "—";
          const stText = h.undone ? "Đã hoàn tác ↶" : "Hoàn tất ✓";
          const stCls = h.undone ? "fz-st-cancelled" : "fz-st-completed";
          const actionHtml =
            h.undoable && !h.undone
              ? `<button type="button" class="fz-icon-btn fz-btn-undo-one" style="height:22px" data-undo-id="${h.id}" title="Đưa về thư mục cũ">↶ Hoàn tác</button>`
              : "—";
          return `
            <tr>
              <td><span class="fz-hist-pill fz-hist-${escHtml(h.type)}">${escHtml(h.label)}</span></td>
              <td title="${escHtml(h.name)}">${escHtml(h.name)}</td>
              <td title="${escHtml(pathText)}" style="color:var(--text-3)">${escHtml(pathText)}</td>
              <td style="color:var(--text-3);font-family:ui-monospace,Consolas,monospace;font-size:11px">${escHtml(h.time)}</td>
              <td><span class="fz-st-badge ${stCls}">${stText}</span></td>
              <td>${actionHtml}</td>
            </tr>
          `;
        })
        .join("");
      return;
    }

    const visibleJobs =
      curTab === "done" ? doneJobs : curTab === "failed" ? failedJobs : activeJobs;

    if (visibleJobs.length === 0) {
      const emptyMsg =
        curTab === "done"
          ? "Chưa có tiến trình nào hoàn tất"
          : curTab === "failed"
            ? "Không có tiến trình nào bị lỗi"
            : "Không có tiến trình nào đang chạy";
      tbody.innerHTML = `<tr><td colspan="6" style="text-align:center;color:var(--text-3);padding:18px">${emptyMsg}</td></tr>`;
      return;
    }

    tbody.innerHTML = visibleJobs
      .map((j) => {
        const dirLabel =
          j.direction === "upload"
            ? `<span class="fz-dir-pill is-up">${FZ_ICONS.upload} Upload</span>`
            : j.direction === "delete_remote"
              ? `<span class="fz-dir-pill is-del">${FZ_ICONS.trash} Xóa (Host)</span>`
              : j.direction === "delete_local"
                ? `<span class="fz-dir-pill is-del">${FZ_ICONS.trash} Xóa (Local)</span>`
                : `<span class="fz-dir-pill is-down">${FZ_ICONS.download} Tải về</span>`;
        const dest = j.direction === "upload" || j.direction === "delete_remote" ? j.remotePath : j.localPath;
        const pct = j.totalBytes > 0 ? Math.min(100, Math.round((j.transferredBytes / j.totalBytes) * 100)) : 0;
        let stText = j.status;
        if (j.status === "running") {
          stText =
            j.totalBytes > 0
              ? `${j.batchNote ? j.batchNote + " • " : ""}${pct}%`
              : j.batchNote || "Đang xử lý...";
        }
        else if (j.status === "zipping") stText = j.batchNote || "Đang nén Zip...";
        else if (j.status === "extracting") stText = "Đang giải nén...";
        else if (j.status === "completed") stText = j.batchNote ? `${j.batchNote}` : "Hoàn tất ✓";
        else if (j.status === "skipped") stText = "Bỏ qua trùng";
        else if (j.status === "queued") stText = "Đang chờ";
        else if (j.status === "cancelled") stText = "Đã hủy";
        else if (j.status === "failed") stText = `Lỗi: ${j.error || "Thất bại"}`;

        const canCancel = isActiveStatus(j.status);
        const canRetry = isFailedStatus(j.status) && !String(j.direction || "").startsWith("delete_");
        const canOpenLocal = j.status === "completed" && j.direction === "download" && !!j.localPath;
        const actionHtml = canCancel
          ? `<button type="button" class="fz-icon-btn" style="height:22px" data-cancel-id="${j.id}">Hủy</button>`
          : canRetry
            ? `<button type="button" class="fz-icon-btn fz-btn-retry-one" style="height:22px" data-retry-id="${j.id}" title="Chạy lại mục này">${FZ_ICONS.refresh} Thử lại</button>`
            : canOpenLocal
              ? `<button type="button" class="fz-icon-btn fz-btn-open-local" style="height:22px" data-open-local="${escHtml(j.localPath)}" title="Mở thư mục đích trên máy tính">${FZ_ICONS.folderOpen} Mở</button>`
              : "—";
        return `
          <tr>
            <td>${dirLabel}</td>
            <td title="${escHtml(j.name)}">${escHtml(j.name)}</td>
            <td title="${escHtml(dest)}" style="color:var(--text-3)">${escHtml(dest)}</td>
            <td>${j.totalBytes > 0 ? formatBytes(j.totalBytes) : "—"}</td>
            <td><span class="fz-st-badge fz-st-${escHtml(j.status)}" title="${escHtml(stText)}">${escHtml(stText)}</span></td>
            <td>${actionHtml}</td>
          </tr>
        `;
      })
      .join("");
  }

  // ---------- Context Menu & Actions ----------
  function closeCtxMenu() {
    getEl("fzCtxMenu")?.classList.remove("is-open");
  }

  function onRowContextMenu(paneKey, idx, entry, ev) {
    ev.preventDefault();
    ev.stopPropagation();
    const pState = state[paneKey];
    if (!pState.selected.has(entry.path)) {
      pState.selected.clear();
      pState.selected.add(entry.path);
      pState.lastClickedIdx = idx;
      syncSelectionDom(paneKey);
    }
    const sel = getSelectedItems(paneKey);
    const single = sel.length === 1 ? sel[0] : null;
    const menu = getEl("fzCtxMenu");
    if (!menu) return;

    const items = [];
    if (paneKey === "local") {
      items.push({
        icon: FZ_ICONS.upload,
        label: `Upload lên Host (${sel.length})`,
        disabled: !state.connected,
        action: () => queueTransfer("upload"),
      });
      if (single && !single.isDir) {
        items.push({ icon: FZ_ICONS.edit, label: "Mở / Sửa bằng Code Editor", action: () => openFileSmart("local", single.path) });
        items.push({ icon: FZ_ICONS.rename, label: "Sửa nhanh tại chỗ", action: () => openQuickEditor("local", single.path) });
      }
      items.push({ sep: true });
      items.push({ icon: FZ_ICONS.folderPlus, label: "Tạo thư mục mới", action: () => promptCreateFolder("local") });
      items.push({ icon: FZ_ICONS.filePlus, label: "Tạo tệp mới", action: () => promptCreateFile("local") });
      if (single) {
        items.push({ icon: FZ_ICONS.rename, label: "Đổi tên (F2)", action: () => promptRename("local", single) });
      }
      items.push({
        icon: FZ_ICONS.folderOpen,
        label: "Mở trong File Explorer",
        action: () => fzInvoke("fz_open_local_in_explorer", { path: single ? single.path : state.local.path }),
      });
      items.push({ icon: FZ_ICONS.copy, label: "Sao chép đường dẫn", action: () => copyText(single ? single.path : state.local.path) });
      items.push({ sep: true });
      items.push({ icon: FZ_ICONS.trash, label: `Xóa (${sel.length})`, danger: true, action: () => confirmDelete("local", sel) });
    } else {
      if (single && single.isDir) {
        items.push({
          icon: FZ_ICONS.package,
          label: "Tải Full Source + SQL (.zip)",
          disabled: !state.connected,
          action: () => triggerDownloadFullProjectZip(single.path, false),
        });
        items.push({
          icon: FZ_ICONS.package,
          label: "Tải Source + SQL rỗng (.zip)",
          disabled: !state.connected,
          action: () => triggerDownloadFullProjectZip(single.path, true),
        });
      }
      items.push({
        icon: FZ_ICONS.download,
        label: `Download về Local (${sel.length})`,
        disabled: !state.connected,
        action: () => queueTransfer("download"),
      });
      if (single && !single.isDir) {
        items.push({ icon: FZ_ICONS.edit, label: "Mở / Sửa bằng Code Editor", action: () => openFileSmart("remote", single.path) });
        items.push({ icon: FZ_ICONS.rename, label: "Sửa nhanh trên Host", action: () => openQuickEditor("remote", single.path) });
      }
      if (single && !single.isDir && single.name.toLowerCase().endsWith(".zip")) {
        items.push({
          icon: FZ_ICONS.package,
          label: "Giải nén .zip tại đây (DirectAdmin)",
          action: () => extractRemoteZip(single.path),
        });
      }
      items.push({ sep: true });
      items.push({ icon: FZ_ICONS.folderPlus, label: "Tạo thư mục mới", action: () => promptCreateFolder("remote") });
      items.push({ icon: FZ_ICONS.filePlus, label: "Tạo tệp mới", action: () => promptCreateFile("remote") });
      if (single) {
        items.push({ icon: FZ_ICONS.rename, label: "Đổi tên / Di chuyển (F2)", action: () => promptRename("remote", single) });
      }
      items.push({ icon: FZ_ICONS.shield, label: "Phân quyền (Chmod)", action: () => openChmodModal(sel) });
      items.push({ icon: FZ_ICONS.copy, label: "Sao chép đường dẫn Host", action: () => copyText(single ? single.path : state.remote.path) });
      if (single && state.activeServer?.webDomain) {
        const webUrl = buildRemotePublicUrl(single.path);
        if (webUrl) {
          items.push({ icon: FZ_ICONS.link, label: "Sao chép URL Web", action: () => copyText(webUrl) });
        }
      }
      items.push({ sep: true });
      items.push({ icon: FZ_ICONS.trash, label: `Xóa trên Host (${sel.length})`, danger: true, action: () => confirmDelete("remote", sel) });
    }

    showCustomCtxMenu(ev, items);
  }

  function showCustomCtxMenu(ev, items) {
    const menu = getEl("fzCtxMenu");
    if (!menu) return;
    menu.innerHTML = "";
    items.forEach((it) => {
      if (it.sep) {
        const sep = document.createElement("div");
        sep.className = "fz-ctx-sep";
        menu.appendChild(sep);
        return;
      }
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "fz-ctx-item" + (it.danger ? " is-danger" : "");
      btn.disabled = !!it.disabled;
      if (it.icon) {
        btn.innerHTML = `<span class="fz-ctx-ic">${it.icon}</span><span>${escHtml(it.label)}</span>`;
      } else {
        btn.textContent = it.label;
      }
      btn.onclick = () => {
        closeCtxMenu();
        it.action();
      };
      menu.appendChild(btn);
    });

    const vw = window.innerWidth;
    const vh = window.innerHeight;
    menu.classList.add("is-open");
    const rect = menu.getBoundingClientRect();
    menu.style.left = `${Math.min(ev.clientX, vw - rect.width - 10)}px`;
    menu.style.top = `${Math.min(ev.clientY, vh - rect.height - 10)}px`;
  }

  function buildRemotePublicUrl(absPath) {
    const dom = (state.activeServer?.webDomain || "").trim();
    if (!dom) return "";
    const idx = absPath.indexOf("/public_html");
    if (idx < 0) return "";
    const rel = absPath.slice(idx + "/public_html".length);
    return `https://${dom}${rel || "/"}`;
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      showToast("Đã sao chép vào Clipboard", "success");
    } catch (_) {}
  }

  function askInAppPrompt({
    title = "Nhập thông tin",
    subtitle = "",
    defaultValue = "",
    placeholder = "",
    okText = "Xác nhận",
    icon = "",
    selectStem = false,
  } = {}) {
    return new Promise((resolve) => {
      const modal = getEl("fzModalPrompt");
      const titleEl = getEl("fzPromptTitle");
      const subEl = getEl("fzPromptSub");
      const inputEl = getEl("fzPromptInput");
      const errEl = getEl("fzPromptErr");
      const okBtn = getEl("fzPromptOkBtn");
      const cancelBtn = getEl("fzPromptCancelBtn");
      const closeBtn = getEl("fzPromptCloseBtn");
      if (!modal || !inputEl) {
        resolve(null);
        return;
      }

      if (titleEl) {
        titleEl.innerHTML = `${icon ? `<span style="color:var(--primary);display:inline-flex">${icon}</span>` : ""}<span>${escHtml(title)}</span>`;
      }
      if (subEl) {
        subEl.textContent = subtitle || "";
        subEl.style.display = subtitle ? "block" : "none";
      }
      if (errEl) {
        errEl.style.display = "none";
        errEl.textContent = "";
      }
      if (okBtn) okBtn.textContent = okText;

      inputEl.value = defaultValue || "";
      inputEl.placeholder = placeholder || "";
      modal.classList.add("open");

      const finish = (val) => {
        modal.classList.remove("open");
        okBtn.onclick = null;
        cancelBtn.onclick = null;
        closeBtn.onclick = null;
        inputEl.onkeydown = null;
        resolve(val);
      };

      const submit = () => {
        const val = inputEl.value.trim();
        if (!val) {
          if (errEl) {
            errEl.textContent = "Vui lòng không để trống!";
            errEl.style.display = "block";
          }
          inputEl.focus();
          return;
        }
        finish(val);
      };

      okBtn.onclick = submit;
      cancelBtn.onclick = () => finish(null);
      closeBtn.onclick = () => finish(null);
      inputEl.onkeydown = (ev) => {
        if (ev.key === "Enter") {
          ev.preventDefault();
          submit();
        } else if (ev.key === "Escape") {
          ev.preventDefault();
          finish(null);
        } else if (errEl && errEl.style.display !== "none") {
          errEl.style.display = "none";
        }
      };

      requestAnimationFrame(() => {
        inputEl.focus();
        if (selectStem && inputEl.value.includes(".")) {
          const dot = inputEl.value.lastIndexOf(".");
          if (dot > 0) inputEl.setSelectionRange(0, dot);
          else inputEl.select();
        } else {
          inputEl.select();
        }
      });
    });
  }

  async function promptCreateFile(paneKey) {
    if (paneKey === "remote" && (!state.connected || !state.activeServer)) {
      showToast("Hãy kết nối máy chủ trước khi tạo tệp!", "error");
      return;
    }
    const curDir = paneKey === "local" ? state.local.path : state.remote.path;
    const clean = await askInAppPrompt({
      title: paneKey === "remote" ? "Tạo tệp mới trên Host" : "Tạo tệp mới",
      subtitle: `Trong: ${curDir}`,
      defaultValue: "",
      placeholder: "VD: test.php, .htaccess, index.html...",
      okText: "Tạo tệp",
      icon: FZ_ICONS.filePlus,
    });
    if (!clean) return;
    if (/[\\/]/.test(clean) || clean === "." || clean === "..") {
      showToast("Tên tệp không hợp lệ!", "error");
      return;
    }
    const dup = (state[paneKey].entries || []).find((e) =>
      paneKey === "local" ? e.name.toLowerCase() === clean.toLowerCase() : e.name === clean
    );
    if (dup) {
      showToast(`"${clean}" đã tồn tại trong thư mục này, từ chối ghi đè!`, "error");
      return;
    }
    try {
      const newPath =
        paneKey === "local"
          ? joinLocalPath(state.local.path, clean)
          : joinRemotePath(state.remote.path, clean);
      await fzInvoke("fz_remote_save_text", {
        server: paneKey === "remote" ? state.activeServer : null,
        path: newPath,
        content: "",
        isLocal: paneKey === "local",
      });
      recordHistoryEntry({
        type: "mkdir",
        pane: paneKey,
        label: paneKey === "remote" ? "Tạo tệp (Host)" : "Tạo tệp (Local)",
        name: clean,
        fromDir: curDir,
        toDir: newPath,
      });
      if (paneKey === "local") await loadLocalDir(state.local.path);
      else await loadRemoteDir(state.remote.path, true);
      showToast(`Đã tạo tệp "${clean}"`, "success");
    } catch (e) {
      showToast(`Lỗi tạo tệp: ${e}`, "error");
    }
  }

  async function promptCreateFolder(paneKey) {
    const curDir = paneKey === "local" ? state.local.path : state.remote.path;
    const clean = await askInAppPrompt({
      title: "Tạo thư mục mới",
      subtitle: `Trong: ${curDir}`,
      defaultValue: "",
      placeholder: "Nhập tên thư mục...",
      okText: "Tạo thư mục",
      icon: FZ_ICONS.folderPlus,
    });
    if (!clean) return;
    try {
      if (paneKey === "local") {
        const mkPath = joinLocalPath(state.local.path, clean);
        await fzInvoke("fz_local_mkdir", { path: mkPath });
        recordHistoryEntry({
          type: "mkdir",
          pane: "local",
          label: "Tạo thư mục",
          name: clean,
          fromDir: state.local.path,
          toDir: mkPath,
        });
        await loadLocalDir(state.local.path);
      } else {
        const mkPath = joinRemotePath(state.remote.path, clean);
        await fzInvoke("fz_remote_mkdir", {
          server: state.activeServer,
          path: mkPath,
        });
        recordHistoryEntry({
          type: "mkdir",
          pane: "remote",
          label: "Tạo thư mục",
          name: clean,
          fromDir: state.remote.path,
          toDir: mkPath,
        });
        await loadRemoteDir(state.remote.path, true);
      }
      showToast(`Đã tạo thư mục "${clean}"`, "success");
    } catch (e) {
      showToast(`Lỗi tạo thư mục: ${e}`, "error");
    }
  }

  async function promptRename(paneKey, entry) {
    const curDir = paneKey === "local" ? state.local.path : state.remote.path;
    const clean = await askInAppPrompt({
      title: entry.isDir ? "Đổi tên thư mục" : "Đổi tên tệp",
      subtitle: `Tại: ${curDir}`,
      defaultValue: entry.name,
      placeholder: "Nhập tên mới...",
      okText: "Đổi tên",
      icon: FZ_ICONS.rename,
      selectStem: !entry.isDir,
    });
    if (!clean || clean === entry.name) return;
    try {
      if (paneKey === "local") {
        const toPath = joinLocalPath(state.local.path, clean);
        await fzInvoke("fz_local_rename", {
          fromPath: entry.path,
          toPath,
        });
        recordHistoryEntry({
          type: "rename",
          pane: "local",
          label: "Đổi tên (Local)",
          name: entry.name,
          fromDir: entry.name,
          toDir: clean,
          undoable: true,
          undoPayload: { pane: "local", currentPath: toPath, origPath: entry.path },
        });
        await loadLocalDir(state.local.path);
      } else {
        const toPath = clean.startsWith("/") ? clean : joinRemotePath(state.remote.path, clean);
        await fzInvoke("fz_remote_rename", {
          server: state.activeServer,
          fromPath: entry.path,
          toPath,
        });
        recordHistoryEntry({
          type: "rename",
          pane: "remote",
          label: "Đổi tên (Host)",
          name: entry.name,
          fromDir: entry.name,
          toDir: clean,
          undoable: true,
          undoPayload: { pane: "remote", currentPath: toPath, origPath: entry.path, server: { ...state.activeServer } },
        });
        await loadRemoteDir(state.remote.path, true);
      }
      showToast("Đổi tên thành công", "success");
    } catch (e) {
      showToast(`Lỗi đổi tên: ${e}`, "error");
    }
  }

  function askInAppConfirm(title, message, itemNames = []) {
    return new Promise((resolve) => {
      const modal = getEl("fzModalConfirm");
      if (!modal) {
        resolve(window.confirm(message));
        return;
      }
      getEl("fzConfirmTitle").textContent = title || "Xác nhận xóa";
      getEl("fzConfirmMsg").textContent = message || "";
      const listEl = getEl("fzConfirmList");
      if (itemNames.length > 0) {
        listEl.style.display = "block";
        listEl.innerHTML =
          itemNames
            .slice(0, 30)
            .map((n) => `<div>• ${escHtml(n)}</div>`)
            .join("") +
          (itemNames.length > 30
            ? `<div style="color:var(--text-3)">... và ${itemNames.length - 30} mục khác</div>`
            : "");
      } else {
        listEl.style.display = "none";
        listEl.innerHTML = "";
      }

      const okBtn = getEl("fzConfirmOkBtn");
      const cancelBtn = getEl("fzConfirmCancelBtn");
      const closeBtn = getEl("fzConfirmCloseBtn");
      const cleanup = (ans) => {
        modal.classList.remove("open");
        okBtn.onclick = null;
        cancelBtn.onclick = null;
        closeBtn.onclick = null;
        resolve(ans);
      };
      okBtn.onclick = () => cleanup(true);
      cancelBtn.onclick = () => cleanup(false);
      closeBtn.onclick = () => cleanup(false);
      modal.classList.add("open");
    });
  }

  async function confirmDelete(paneKey, items) {
    if (!items || items.length === 0) return;
    const label = items.length === 1 ? `"${items[0].name}"` : `${items.length} mục đã chọn`;
    const ok = await askInAppConfirm(
      `Xác nhận xóa trên ${paneKey === "remote" ? "Host" : "Local"}`,
      `Bạn có chắc chắn muốn xóa ${label}? Hành động này không thể hoàn tác.`,
      items.map((e) => (e.isDir ? `📁 ${e.name}/` : e.name)),
    );
    if (!ok) return;

    const drawer = getEl("fzQueueDrawer");
    if (drawer?.classList.contains("is-collapsed")) {
      drawer.classList.remove("is-collapsed");
      state.queue.collapsed = false;
    }

    showToast(`Đang đưa tác vụ xóa ${label} vào hàng đợi...`, "info");
    try {
      if (paneKey === "local") {
        await fzInvoke("fz_local_delete", { paths: items.map((e) => e.path) });
      } else {
        await fzInvoke("fz_remote_delete", {
          server: state.activeServer,
          items: items.map((e) => ({ path: e.path, isDir: !!e.isDir })),
        });
      }
    } catch (e) {
      showToast(`Lỗi khi bắt đầu xóa: ${e}`, "error");
    }
  }

  async function extractRemoteZip(zipPath) {
    try {
      await fzInvoke("fz_remote_extract_zip", {
        server: state.activeServer,
        zipPath,
        destDir: state.remote.path,
      });
      await loadRemoteDir(state.remote.path, true);
      showToast("Đã giải nén tệp zip trên Host!", "success");
    } catch (e) {
      showToast(`Lỗi giải nén: ${e}`, "error");
    }
  }

  async function openFileSmart(paneKey, filePath) {
    try {
      const res = await fzInvoke("fz_open_file_in_editor", {
        server: paneKey === "remote" ? state.activeServer : null,
        path: filePath,
        isLocal: paneKey === "local",
      });
      if (res?.status === "no_editor") {
        await openQuickEditor(paneKey, filePath);
        return;
      }
      if (res?.mode === "external_local") {
        showToast("Đã mở tệp bằng Code Editor đã cấu hình", "info");
      } else if (res?.mode === "external_remote") {
        showToast(
          state.autoSaveExt
            ? "Đã mở tệp bằng Code Editor (Auto-Lưu Host đang bật)"
            : "Đã mở tệp bằng Code Editor — khi bạn Lưu sẽ hỏi cập nhật lên Host",
          "info"
        );
      }
    } catch (e) {
      showToast(`${e}`, "error");
    }
  }

  function setExtAutoSave(enabled) {
    state.autoSaveExt = !!enabled;
    localStorage.setItem(LS_EXT_AUTO_SAVE, state.autoSaveExt ? "1" : "0");
    const chkToolbar = getEl("fzChkAutoSaveExt");
    if (chkToolbar) chkToolbar.checked = state.autoSaveExt;
    const chkModal = getEl("fzExtSaveAutoFuture");
    if (chkModal) chkModal.checked = state.autoSaveExt;
  }

  async function autoUploadEditedFile(item) {
    try {
      await fzInvoke("fz_confirm_upload_edited", {
        watchId: item.watchId,
        stopWatching: false,
      });
      recordHistoryEntry({
        type: "save",
        pane: "remote",
        label: "Tự động lưu (Editor)",
        name: item.fileName || item.remotePath,
        fromDir: "",
        toDir: item.remotePath,
      });
      showToast(`Đã tự động lưu "${item.fileName}" lên Host!`, "success");
      if (
        state.connected &&
        getParentDirOf("remote", item.remotePath) === normalizePathForCompare("remote", state.remote.path)
      ) {
        await loadRemoteDir(state.remote.path, true);
      }
    } catch (e) {
      showToast(`Lỗi tự động lưu lên Host: ${e}`, "error");
    }
  }

  function processNextExtChangePrompt() {
    if (state.activeExtPrompt || state.extChangeQueue.length === 0) return;
    const item = state.extChangeQueue.shift();
    if (state.autoSaveExt) {
      autoUploadEditedFile(item);
      processNextExtChangePrompt();
      return;
    }
    state.activeExtPrompt = item;
    getEl("fzExtSaveFileName").textContent = item.fileName || item.remotePath;
    getEl("fzExtSaveRemotePath").textContent = `${item.remotePath} (${formatBytes(item.size || 0)})`;
    const cb = getEl("fzExtSaveStopWatch");
    if (cb) cb.checked = false;
    const cbAuto = getEl("fzExtSaveAutoFuture");
    if (cbAuto) cbAuto.checked = !!state.autoSaveExt;
    getEl("fzModalExternalSave")?.classList.add("open");
    getEl("fzExtSaveYesBtn")?.focus();
  }

  async function resolveExtChangePrompt(saveToHost) {
    const item = state.activeExtPrompt;
    const modal = getEl("fzModalExternalSave");
    const stopWatching = !!getEl("fzExtSaveStopWatch")?.checked;
    const autoFuture = !!getEl("fzExtSaveAutoFuture")?.checked;
    if (!item) {
      modal?.classList.remove("open");
      return;
    }
    const yesBtn = getEl("fzExtSaveYesBtn");
    if (saveToHost) {
      if (autoFuture && !state.autoSaveExt) {
        setExtAutoSave(true);
      }
      if (yesBtn) yesBtn.disabled = true;
      try {
        await fzInvoke("fz_confirm_upload_edited", {
          watchId: item.watchId,
          stopWatching,
        });
        recordHistoryEntry({
          type: "save",
          pane: "remote",
          label: "Lưu từ Editor",
          name: item.fileName || item.remotePath,
          fromDir: "",
          toDir: item.remotePath,
        });
        showToast(`Đã lưu thay đổi "${item.fileName}" lên Host!`, "success");
        if (state.connected) await loadRemoteDir(state.remote.path, true);
      } catch (e) {
        showToast(`Lỗi lưu lên Host: ${e}`, "error");
      } finally {
        if (yesBtn) yesBtn.disabled = false;
      }
    } else if (stopWatching) {
      try {
        await fzInvoke("fz_stop_edit_watch", { watchId: item.watchId });
      } catch (_) {}
    }
    state.activeExtPrompt = null;
    modal?.classList.remove("open");
    processNextExtChangePrompt();
  }

  async function openQuickEditor(paneKey, filePath) {
    try {
      const res = await fzInvoke("fz_remote_read_text", {
        server: paneKey === "remote" ? state.activeServer : null,
        path: filePath,
        isLocal: paneKey === "local",
      });
      state.editTarget = { paneKey, path: filePath };
      getEl("fzEditorTitle").textContent = `Sửa nhanh (${paneKey === "remote" ? "Host" : "Local"})`;
      getEl("fzEditorPathHint").textContent = filePath;
      getEl("fzEditorTextarea").value = res.content || "";
      getEl("fzModalEditor").classList.add("open");
    } catch (e) {
      showToast(`${e}`, "error");
    }
  }

  async function saveQuickEditor() {
    if (!state.editTarget) return;
    const { paneKey, path } = state.editTarget;
    const content = getEl("fzEditorTextarea")?.value ?? "";
    const btn = getEl("fzEditorSaveBtn");
    if (btn) btn.disabled = true;
    try {
      await fzInvoke("fz_remote_save_text", {
        server: paneKey === "remote" ? state.activeServer : null,
        path,
        content,
        isLocal: paneKey === "local",
      });
      getEl("fzModalEditor").classList.remove("open");
      recordHistoryEntry({
        type: "save",
        pane: paneKey,
        label: paneKey === "remote" ? "Sửa nhanh (Host)" : "Sửa nhanh (Local)",
        name: path.split(/[\\/]/).pop() || path,
        fromDir: "",
        toDir: path,
      });
      if (paneKey === "remote") await loadRemoteDir(state.remote.path, true);
      else await loadLocalDir(state.local.path);
      showToast("Đã lưu tệp thành công!", "success");
    } catch (e) {
      showToast(`Lỗi lưu tệp: ${e}`, "error");
    } finally {
      if (btn) btn.disabled = false;
    }
  }

  function openChmodModal(items) {
    state.chmodTargets = items.map((e) => e.path);
    const firstMode = (items[0]?.perms || "0644").replace(/^0/, "");
    const octalInput = getEl("fzChmodOctal");
    octalInput.value = /^[0-7]{3,4}$/.test(firstMode) ? firstMode.padStart(4, "0") : "0644";
    syncChmodCheckboxesFromOctal();
    getEl("fzModalChmod").classList.add("open");
  }

  function syncChmodCheckboxesFromOctal() {
    const val = (getEl("fzChmodOctal")?.value || "0644").slice(-3).padStart(3, "0");
    const digits = [parseInt(val[0], 8) || 0, parseInt(val[1], 8) || 0, parseInt(val[2], 8) || 0];
    document.querySelectorAll(".fz-perm-cb").forEach((cb) => {
      const bit = cb.dataset.bit || "000";
      const groupIdx = bit[0] !== "0" ? 0 : bit[1] !== "0" ? 1 : 2;
      const mask = parseInt(bit[groupIdx], 10);
      cb.checked = (digits[groupIdx] & mask) !== 0;
    });
  }

  function syncOctalFromChmodCheckboxes() {
    const sums = [0, 0, 0];
    document.querySelectorAll(".fz-perm-cb").forEach((cb) => {
      if (!cb.checked) return;
      const bit = cb.dataset.bit || "000";
      const groupIdx = bit[0] !== "0" ? 0 : bit[1] !== "0" ? 1 : 2;
      sums[groupIdx] += parseInt(bit[groupIdx], 10);
    });
    getEl("fzChmodOctal").value = `0${sums[0]}${sums[1]}${sums[2]}`;
  }

  async function applyChmod() {
    const mode = (getEl("fzChmodOctal")?.value || "").trim();
    if (!state.chmodTargets.length) return;
    try {
      await fzInvoke("fz_remote_chmod", {
        server: state.activeServer,
        paths: state.chmodTargets,
        mode,
      });
      getEl("fzModalChmod").classList.remove("open");
      await loadRemoteDir(state.remote.path, true);
      showToast(`Đã Chmod ${mode} thành công`, "success");
    } catch (e) {
      showToast(`Lỗi Chmod: ${e}`, "error");
    }
  }

  function bindEvents() {
    getEl("fzBtnOpenSiteManager")?.addEventListener("click", openSiteManagerModal);
    getEl("fzQuickSiteSelect")?.addEventListener("change", (ev) => {
      state.selectedQuickSiteKey = ev.target.value;
      localStorage.setItem(LS_SELECTED_SITE, state.selectedQuickSiteKey);
    });

    getEl("fzBtnConnect")?.addEventListener("click", () => connectRemote());
    getEl("fzBtnDisconnect")?.addEventListener("click", disconnectRemote);
    getEl("fzEngineBadge")?.addEventListener("click", () => openConnDiagModal());
    getEl("fzDiagCloseBtn")?.addEventListener("click", () => getEl("fzModalConnDiag")?.classList.remove("open"));
    getEl("fzDiagCloseBtn2")?.addEventListener("click", () => getEl("fzModalConnDiag")?.classList.remove("open"));
    getEl("fzDiagRunBtn")?.addEventListener("click", () => runConnDiagnostics());

    // Site Manager Modal Actions
    getEl("fzSmCloseBtn")?.addEventListener("click", () => getEl("fzModalSiteManager").classList.remove("open"));
    getEl("fzSmCancelBtn")?.addEventListener("click", () => getEl("fzModalSiteManager").classList.remove("open"));
    getEl("fzSmBtnNewFolder")?.addEventListener("click", createCustomFolder);
    getEl("fzSmBtnNewSite")?.addEventListener("click", createCustomSite);
    getEl("fzSmBtnDuplicate")?.addEventListener("click", duplicateSelectedSiteManagerItem);
    getEl("fzSmBtnDelete")?.addEventListener("click", deleteSelectedSiteManagerItem);
    getEl("fzSmSaveOnlyBtn")?.addEventListener("click", async () => {
      try {
        await saveCustomSitesToDisk();
        showToast("Đã lưu danh sách Host riêng!", "success");
      } catch (e) {
        showToast(`Lỗi lưu danh sách Host: ${e}`, "error");
      }
    });
    getEl("fzSmConnectNowBtn")?.addEventListener("click", () => connectFromSiteManager());

    getEl("fzLocalUpBtn")?.addEventListener("click", () => {
      if (state.local.parent) loadLocalDir(state.local.parent);
    });
    getEl("fzRemoteUpBtn")?.addEventListener("click", () => {
      if (!state.connected) return;
      const parts = state.remote.path.split("/").filter(Boolean);
      parts.pop();
      loadRemoteDir("/" + parts.join("/"), false);
    });

    getEl("fzLocalPathInput")?.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") loadLocalDir(ev.target.value);
    });
    getEl("fzRemotePathInput")?.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" && state.connected) loadRemoteDir(ev.target.value, false);
    });

    getEl("fzLocalFilter")?.addEventListener("input", (ev) => {
      state.local.filter = ev.target.value;
      applyFilterAndSort("local");
    });
    getEl("fzRemoteFilter")?.addEventListener("input", (ev) => {
      state.remote.filter = ev.target.value;
      applyFilterAndSort("remote");
    });

    getEl("fzLocalMkdirBtn")?.addEventListener("click", () => promptCreateFolder("local"));
    getEl("fzLocalNewFileBtn")?.addEventListener("click", () => promptCreateFile("local"));
    getEl("fzRemoteMkdirBtn")?.addEventListener("click", () => state.connected && promptCreateFolder("remote"));
    getEl("fzRemoteNewFileBtn")?.addEventListener("click", () => state.connected && promptCreateFile("remote"));
    getEl("fzLocalRefreshBtn")?.addEventListener("click", () => loadLocalDir(state.local.path));
    getEl("fzRemoteRefreshBtn")?.addEventListener("click", () => state.connected && loadRemoteDir(state.remote.path, true));

    // Right-click empty background in Remote Pane shows context menu for current folder (including Tải Full Source + SQL)
    getEl("fzRemoteTableWrap")?.addEventListener("contextmenu", (ev) => {
      if (ev.target.closest("tr.fz-row") || !state.connected) return;
      ev.preventDefault();
      ev.stopPropagation();
      showCustomCtxMenu(ev, [
        {
          icon: FZ_ICONS.package,
          label: "Tải Full Source + SQL (.zip)",
          action: () => triggerDownloadFullProjectZip(state.remote.path, false),
        },
        {
          icon: FZ_ICONS.package,
          label: "Tải Source + SQL rỗng (.zip)",
          action: () => triggerDownloadFullProjectZip(state.remote.path, true),
        },
        { sep: true },
        { icon: FZ_ICONS.folderPlus, label: "Tạo thư mục mới", action: () => promptCreateFolder("remote") },
        { icon: FZ_ICONS.filePlus, label: "Tạo tệp mới", action: () => promptCreateFile("remote") },
        { icon: FZ_ICONS.refresh, label: "Làm mới (bỏ qua cache)", action: () => loadRemoteDir(state.remote.path, true) },
      ]);
    });

    document.querySelectorAll("#fzRemoteRoots .fz-root-chip").forEach((btn) => {
      btn.addEventListener("click", () => {
        const p = btn.dataset.rpath;
        if (p && state.connected) loadRemoteDir(p, false);
      });
    });

    getEl("fzBtnUploadSelected")?.addEventListener("click", () => queueTransfer("upload"));
    getEl("fzBtnDownloadSelected")?.addEventListener("click", () => queueTransfer("download"));

    document.querySelectorAll(".fz-table th[data-sort]").forEach((th) => {
      th.addEventListener("click", () => {
        const pane = th.dataset.pane;
        const field = th.dataset.sort;
        if (state[pane].sortBy === field) state[pane].sortAsc = !state[pane].sortAsc;
        else {
          state[pane].sortBy = field;
          state[pane].sortAsc = true;
        }
        applyFilterAndSort(pane);
      });
    });

    ["local", "remote"].forEach((paneKey) => {
      const wrap = getEl(paneKey === "local" ? "fzLocalTableWrap" : "fzRemoteTableWrap");
      wrap?.addEventListener("scroll", () => {
        if (wrap.scrollTop + wrap.clientHeight >= wrap.scrollHeight - 120) {
          renderPaneTable(paneKey, false);
        }
      });
      wrap?.addEventListener("click", (ev) => {
        if (Date.now() < state.suppressClickUntil) return;
        if (ev.target.closest("tr.fz-row, thead")) return;
        if (state[paneKey].selected.size > 0) {
          state[paneKey].selected.clear();
          state[paneKey].lastClickedIdx = -1;
          syncSelectionDom(paneKey);
        }
      });

      const paneEl = getEl(paneKey === "local" ? "fzPaneLocal" : "fzPaneRemote");
      paneEl?.addEventListener("click", (ev) => {
        if (Date.now() < state.suppressClickUntil) return;
        if (ev.target.closest("tr.fz-row, thead, button, input, select, a")) return;
        if (state[paneKey].selected.size > 0) {
          state[paneKey].selected.clear();
          state[paneKey].lastClickedIdx = -1;
          syncSelectionDom(paneKey);
        }
      });
      paneEl?.addEventListener("focus", () => {
        state.activePane = paneKey;
      });
      paneEl?.addEventListener("keydown", (ev) => {
        if (ev.target && (ev.target.tagName === "INPUT" || ev.target.tagName === "TEXTAREA")) return;
        const sel = getSelectedItems(paneKey);
        if (ev.key === "F5") {
          ev.preventDefault();
          if (paneKey === "local") loadLocalDir(state.local.path);
          else if (state.connected) loadRemoteDir(state.remote.path, true);
        } else if (ev.key === "Backspace") {
          ev.preventDefault();
          getEl(paneKey === "local" ? "fzLocalUpBtn" : "fzRemoteUpBtn")?.click();
        } else if (ev.key === "F2" && sel.length === 1) {
          ev.preventDefault();
          promptRename(paneKey, sel[0]);
        } else if (ev.key === "Delete" && sel.length > 0) {
          ev.preventDefault();
          confirmDelete(paneKey, sel);
        } else if (ev.key === "Enter" && sel.length === 1) {
          ev.preventDefault();
          onRowDoubleClick(paneKey, sel[0]);
        } else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "a") {
          ev.preventDefault();
          state[paneKey].filtered.forEach((e) => state[paneKey].selected.add(e.path));
          syncSelectionDom(paneKey);
        }
      });
    });

    const localPane = getEl("fzPaneLocal");
    const remotePane = getEl("fzPaneRemote");

    // Horizontal splitter between Local and Remote panes
    const splitter = getEl("fzSplitter");
    const workspace = getEl("fzWorkspace");
    splitter?.addEventListener("mousedown", (ev) => {
      ev.preventDefault();
      const startX = ev.clientX;
      const rect = workspace.getBoundingClientRect();
      const leftStart = localPane.getBoundingClientRect().width;
      const onMove = (me) => {
        const dx = me.clientX - startX;
        const pct = Math.max(25, Math.min(75, ((leftStart + dx) / rect.width) * 100));
        localPane.style.flex = `0 0 ${pct}%`;
        remotePane.style.flex = `1 1 ${100 - pct}%`;
      };
      const onUp = () => {
        document.removeEventListener("mousemove", onMove);
        document.removeEventListener("mouseup", onUp);
      };
      document.addEventListener("mousemove", onMove);
      document.addEventListener("mouseup", onUp);
    });

    // Vertical Queue Drawer Resizer
    const qResizer = getEl("fzQueueResizer");
    const qDrawer = getEl("fzQueueDrawer");
    const savedQH = parseInt(localStorage.getItem(LS_QUEUE_HEIGHT) || "0", 10);
    if (qDrawer && savedQH >= 90 && savedQH <= 600) {
      qDrawer.style.height = `${savedQH}px`;
    }
    qResizer?.addEventListener("mousedown", (ev) => {
      if (!qDrawer) return;
      ev.preventDefault();
      if (qDrawer.classList.contains("is-collapsed")) {
        qDrawer.classList.remove("is-collapsed");
        state.queue.collapsed = false;
      }
      qDrawer.classList.add("is-resizing");
      qResizer.classList.add("is-dragging");
      const startY = ev.clientY;
      const startH = qDrawer.getBoundingClientRect().height;
      const onMove = (me) => {
        const maxH = Math.max(220, Math.floor(window.innerHeight * 0.65));
        const nextH = Math.max(90, Math.min(maxH, startH + (startY - me.clientY)));
        qDrawer.style.height = `${nextH}px`;
      };
      const onUp = () => {
        qDrawer.classList.remove("is-resizing");
        qResizer.classList.remove("is-dragging");
        localStorage.setItem(LS_QUEUE_HEIGHT, String(Math.round(qDrawer.getBoundingClientRect().height)));
        document.removeEventListener("mousemove", onMove);
        document.removeEventListener("mouseup", onUp);
      };
      document.addEventListener("mousemove", onMove);
      document.addEventListener("mouseup", onUp);
    });

    // Queue Drawer tabs & buttons
    document.querySelectorAll("#fzQueueTabs .fz-queue-tab").forEach((btn) => {
      btn.addEventListener("click", () => {
        setQueueTab(btn.dataset.qtab || "active");
      });
    });
    getEl("fzBtnCollapseQueue")?.addEventListener("click", () => {
      qDrawer?.classList.toggle("is-collapsed");
      state.queue.collapsed = qDrawer?.classList.contains("is-collapsed");
    });
    getEl("fzBtnCancelAll")?.addEventListener("click", () => fzInvoke("fz_cancel_transfer", { jobId: null }));
    getEl("fzBtnUndoLastMove")?.addEventListener("click", () => {
      const latestUndo = state.history.find((h) => h.undoable && !h.undone);
      if (latestUndo) undoHistoryItem(latestUndo.id);
    });
    getEl("fzBtnRetryFailed")?.addEventListener("click", async () => {
      await fzInvoke("fz_retry_failed", { jobId: null });
      setQueueTab("active");
    });
    getEl("fzBtnClearQueue")?.addEventListener("click", () => {
      if (state.queue.activeTab === "history") {
        state.history = [];
        updateHistoryHeaderControls();
        renderQueueStatus(state.queue);
      } else {
        fzInvoke("fz_clear_finished");
      }
    });
    getEl("fzQueueTbody")?.addEventListener("click", (ev) => {
      const cancelBtn = ev.target.closest("[data-cancel-id]");
      if (cancelBtn) {
        const id = parseInt(cancelBtn.dataset.cancelId, 10);
        if (!Number.isNaN(id)) fzInvoke("fz_cancel_transfer", { jobId: id });
        return;
      }
      const retryBtn = ev.target.closest("[data-retry-id]");
      if (retryBtn) {
        const id = parseInt(retryBtn.dataset.retryId, 10);
        if (!Number.isNaN(id)) fzInvoke("fz_retry_failed", { jobId: id });
        return;
      }
      const undoBtn = ev.target.closest("[data-undo-id]");
      if (undoBtn) {
        const id = parseInt(undoBtn.dataset.undoId, 10);
        if (!Number.isNaN(id)) undoHistoryItem(id);
        return;
      }
      const openLocalBtn = ev.target.closest("[data-open-local]");
      if (openLocalBtn) {
        const p = openLocalBtn.dataset.openLocal;
        if (p) {
          fzInvoke("fz_open_local_in_explorer", { path: p }).catch((e) => {
            showToast(`Không thể mở thư mục đích: ${e}`, "error");
          });
        }
      }
    });

    // Editor & Chmod Modals
    getEl("fzEditorCloseBtn")?.addEventListener("click", () => getEl("fzModalEditor").classList.remove("open"));
    getEl("fzEditorCancelBtn")?.addEventListener("click", () => getEl("fzModalEditor").classList.remove("open"));
    getEl("fzEditorSaveBtn")?.addEventListener("click", saveQuickEditor);
    getEl("fzEditorTextarea")?.addEventListener("keydown", (ev) => {
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "s") {
        ev.preventDefault();
        saveQuickEditor();
      }
    });

    getEl("fzChmodCloseBtn")?.addEventListener("click", () => getEl("fzModalChmod").classList.remove("open"));
    getEl("fzChmodCancelBtn")?.addEventListener("click", () => getEl("fzModalChmod").classList.remove("open"));
    getEl("fzChmodApplyBtn")?.addEventListener("click", applyChmod);
    getEl("fzChmodOctal")?.addEventListener("input", syncChmodCheckboxesFromOctal);
    document.querySelectorAll(".fz-perm-cb").forEach((cb) => cb.addEventListener("change", syncOctalFromChmodCheckboxes));

    const chkAutoSave = getEl("fzChkAutoSaveExt");
    if (chkAutoSave) {
      chkAutoSave.checked = !!state.autoSaveExt;
      chkAutoSave.addEventListener("change", (ev) => {
        setExtAutoSave(!!ev.target.checked);
        showToast(
          state.autoSaveExt
            ? "Đã bật Auto-Lưu lên Host (Ctrl+S trong IDE sẽ tự lưu không hỏi)"
            : "Đã tắt Auto-Lưu — sẽ hỏi xác nhận trước khi lưu lên Host",
          "info"
        );
      });
    }

    getEl("fzExtSaveYesBtn")?.addEventListener("click", () => resolveExtChangePrompt(true));
    getEl("fzExtSaveNoBtn")?.addEventListener("click", () => resolveExtChangePrompt(false));
    getEl("fzExtSaveCloseBtn")?.addEventListener("click", () => resolveExtChangePrompt(false));

    document.addEventListener("click", () => closeCtxMenu());
    document.addEventListener("contextmenu", (ev) => {
      if (!ev.target.closest("#fzPaneLocal") && !ev.target.closest("#fzPaneRemote")) {
        closeCtxMenu();
      }
    });

    const listen = getListen();
    if (listen) {
      listen("fz-queue-update", (ev) => {
        if (ev?.payload) renderQueueStatus(ev.payload);
      });
      listen("fz-external-file-changed", (ev) => {
        const p = ev?.payload;
        if (!p || !p.watchId) return;
        if (state.autoSaveExt) {
          autoUploadEditedFile(p);
          return;
        }
        // Deduplicate queued prompt for same watchId
        state.extChangeQueue = state.extChangeQueue.filter((x) => x.watchId !== p.watchId);
        state.extChangeQueue.push(p);
        processNextExtChangePrompt();
      });
      listen("fz-fullzip-finished", (ev) => {
        const p = ev?.payload;
        if (!p) return;
        const isClean = !!p.clean;
        if (p.status === "success") {
          const sqlNote = p.dbExported
            ? isClean
              ? ` + SQL rỗng (${p.dbName})`
              : ` + SQL (${p.dbName})`
            : " (không có DB)";
          const prefix = isClean ? "Source sạch" : "Full Source";
          showToast(`Đã lưu ${prefix}${sqlNote}: ${p.localPath}`, "success");
          if (state.local.path) loadLocalDir(state.local.path);
        } else if (p.message) {
          showToast(`Lỗi tải ${isClean ? "Source + SQL rỗng" : "Full ZIP"}: ${p.message}`, "error");
        }
      });
      listen("fz-delete-finished", (ev) => {
        const p = ev?.payload;
        if (!p) return;
        if (p.pane === "remote" && state.connected) {
          loadRemoteDir(state.remote.path, true);
        } else if (p.pane === "local" && state.local.path) {
          loadLocalDir(state.local.path);
        }
        if (p.status === "success") {
          recordHistoryEntry({
            type: "delete",
            pane: p.pane,
            label: p.pane === "remote" ? "Xóa (Host)" : "Xóa (Local)",
            name: p.label || "Đã xóa",
            fromDir: p.parentDir || (p.pane === "remote" ? state.remote.path : state.local.path),
            toDir: "Đã xóa khỏi hệ thống",
          });
          showToast(`Đã xóa và xác nhận không còn ${p.label}`, "success");
        } else if (p.status === "cancelled") {
          showToast(`Đã hủy xóa ${p.label}`, "info");
        } else if (p.message) {
          showToast(`Lỗi khi xóa: ${p.message}`, "error");
        }
      });
      listen("tauri://drag-drop", (ev) => {
        const tabActive = getEl("tab-filezilla")?.classList.contains("active");
        if (!tabActive || !state.connected) return;
        const paths = ev?.payload?.paths;
        if (Array.isArray(paths) && paths.length > 0) {
          queueTransfer(
            "upload",
            paths.map((p) => ({ path: p, isDir: false }))
          );
        }
      });
    }
  }

  async function initOnce() {
    if (state.initialized) return;
    state.initialized = true;
    renderShellMarkup();
    bindEvents();
    await Promise.all([loadSiteManagerData(false), loadLocalRoots()]);
    await loadLocalDir(state.wwwRoot || "");
    try {
      const q = await fzInvoke("fz_get_queue_status");
      if (q) renderQueueStatus(q);
    } catch (_) {}
    updateConnectionUi();
  }

  window.FileZillaUI = {
    async onTabActivated() {
      await initOnce();
      await loadSiteManagerData(true);
    },
    async openProjectContext(projectName, category) {
      await initOnce();
      await loadSiteManagerData(true);
      try {
        const ctx = await fzInvoke("fz_resolve_project_context", {
          projectName: projectName || "",
          category: category || "",
        });
        if (ctx.localPath) await loadLocalDir(ctx.localPath);
        let targetSrv = null;
        if (ctx.demoServerId) {
          state.selectedQuickSiteKey = `demo:${ctx.demoServerId}`;
          state.tempSiteOverride = null;
          targetSrv = resolveServerInputByKey(state.selectedQuickSiteKey);
        } else if (ctx.prodServer) {
          state.tempSiteOverride = ctx.prodServer;
          state.selectedQuickSiteKey = "temp";
          targetSrv = ctx.prodServer;
        }
        renderQuickSiteSelect();
        if (targetSrv) {
          await connectRemote(targetSrv);
          if (state.connected && ctx.remoteSubPath) {
            const targetRemote = joinRemotePath(state.activeServer?.ftpRoot || "/", ctx.remoteSubPath);
            loadRemoteDir(targetRemote, false);
          }
        }
      } catch (e) {
        console.error("openProjectContext error:", e);
      }
    },
  };
})();
