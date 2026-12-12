'use strict';
// 0.3.40: a home folder or a volume root is never synced as a project (it holds the whole
// user profile: tens of thousands of files). Shared by the tab start and the folder panel.
(function () {
  function isHomeOrRoot(path) {
    let p = String(path || '').replace(/^\\\\\?\\/, '').replace(/[\\/]+$/, '');
    if (p === '' || p === '~') return true;                       // "/" (trailing slash removed) or ~
    if (/^[A-Za-z]:$/.test(p)) return true;                        // C: (drive root)
    const w = p.replace(/\\/g, '/');
    if (/^[A-Za-z]:\/Users\/[^/]+$/i.test(w)) return true;         // C:\Users\<name>
    if (/^\/(Users|home)\/[^/]+$/.test(w)) return true;            // /Users/<name>, /home/<name>
    if (w === '/root' || w === '/Users' || w === '/home') return true;
    if (/^\/Volumes\/[^/]+$/.test(w)) return true;                 // a mounted volume root
    return false;
  }
  if (typeof window !== "undefined") window.owFolderRules = { isHomeOrRoot };
  if (typeof module === 'object' && module.exports) module.exports = { isHomeOrRoot };
})();
