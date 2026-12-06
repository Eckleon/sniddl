'use strict';
const { contextBridge, ipcRenderer } = require('electron');

// The only bridge the page gets: pin-on-top and app updates.
contextBridge.exposeInMainWorld('sniddl', {
  desktop: true,
  getPinned: () => ipcRenderer.invoke('pin:get'),
  setPinned: on => ipcRenderer.invoke('pin:set', on),
  onPinChanged: cb => ipcRenderer.on('pin-changed', (_e, on) => cb(on)),
  updates: {
    info: () => ipcRenderer.invoke('update:info'),
    check: () => ipcRenderer.invoke('update:check'),
    download: () => ipcRenderer.invoke('update:download'),
    install: () => ipcRenderer.invoke('update:install'),
    onStatus: cb => ipcRenderer.on('update-status', (_e, s) => cb(s)),
  },
});
