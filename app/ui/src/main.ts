import "./app.css";
import { mount } from "svelte";
import App from "./App.svelte";
import { api } from "./lib/api";
import { setLang } from "./lib/i18n.svelte";

// Önce dil öğrenilir ki pencere bir an bile yanlış dilde görünmesin.
api
  .uiLanguage()
  .then(setLang, () => {})
  .then(() => mount(App, { target: document.getElementById("app")! }));
