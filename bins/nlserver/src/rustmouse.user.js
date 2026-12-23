// ==UserScript==
// @name         RustMouse for Onshape
// @namespace    https://github.com/clawntl/RustMouse
// @version      1
// @description  Lets Onshape use a 3D mouse on Linux: it only looks for one on Windows and on a Mac.
// @match        https://cad.onshape.com/documents/*
// @match        https://*.onshape.com/documents/*
// @run-at       document-start
// @grant        none
// ==/UserScript==

Object.defineProperty(Navigator.prototype, 'platform', { get: () => 'Win32' });
