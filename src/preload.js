const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('api', {
  sendNotification: (title, body) => ipcRenderer.send('notification', { title, body }),
  loginWithDiscord: () => ipcRenderer.invoke('discord-login'),
  switchAccount: (accountId) => ipcRenderer.invoke('switch-account', accountId),
  editProfile: (data) => ipcRenderer.invoke('edit-profile', data),
  startVideoCall: (roomId) => ipcRenderer.invoke('start-video-call', roomId),
  startScreenShare: (source) => ipcRenderer.invoke('start-screen-share', source)
});
