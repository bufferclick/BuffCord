const { app, BrowserWindow, globalShortcut, powerMonitor, Tray, nativeImage } = require('electron');
const path = require('path');
const { createClient } = require('@supabase/supabase-js');

let mainWindow = null;
let tray = null;
let isGameMode = false;

// Supabase (Buffer Auth Integration)
const supabaseUrl = process.env.SUPABASE_URL || 'https://your-project.supabase.co';
const supabaseAnonKey = process.env.SUPABASE_ANON_KEY || 'your-anon-key';
const supabase = createClient(supabaseUrl, supabaseAnonKey);

function createWindow() {
  mainWindow = new BrowserWindow({
    width: 1000,
    height: 700,
    webPreferences: {
      nodeIntegration: false,
      contextIsolation: true,
      preload: path.join(__dirname, 'preload.js')
    },
    icon: path.join(__dirname, 'assets/icon.ico')
  });

  // Load the login or main app
  mainWindow.loadFile('src/index.html');

  // Memory optimization: Listen for window blur (switching to game/other tab)
  mainWindow.on('blur', () => {
    if (!isGameMode) {
      enterGameMode();
    }
  });

  // Listen for window focus (coming back from game)
  mainWindow.on('focus', () => {
    if (isGameMode) {
      exitGameMode();
    }
  });

  // Power monitor for system sleep/wake (optional extra optimization)
  powerMonitor.on('shutdown', () => app.quit());

  // Tray icon for quick access
  const iconPath = path.join(__dirname, 'assets/icon.ico');
  const icon = nativeImage.createFromPath(iconPath);
  tray = new Tray(icon);
  const contextMenu = Menu.buildFromTemplate([
    { label: 'BuffCord - Buffer', type: 'normal', enabled: false },
    { type: 'separator' },
    { label: 'Show App', click: () => { mainWindow.show(); } },
    { label: 'Quit', click: () => { app.quit(); } }
  ]);
  tray.setToolTip('BuffCord by Buffer');
  tray.setContextMenu(contextMenu);

  // Game Mode Logic
  function enterGameMode() {
    isGameMode = true;
    // Strip away EVERYTHING: Hide window, stop rendering, pause heavy scripts
    // Only keep ping notification listener
    mainWindow.hide();
    // In a real app, we would also pause webContents execution
    console.log("BuffCord: Game Mode Activated - Stripping UI, keeping ping notifications only");
  }

  function exitGameMode() {
    isGameMode = false;
    // Restore everything
    mainWindow.show();
    console.log("BuffCord: Returning to Window - Restoring UI");
  }

  // Handle Discord Login via Supabase Auth or OAuth
  // (Implementation in renderer/preload)
}

app.whenReady().then(createWindow);

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') {
    app.quit();
  }
});

app.on('activate', () => {
  if (BrowserWindow.getAllWindows().length === 0) {
    createWindow();
  }
});
