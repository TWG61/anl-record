import "./app.css";
import { mount } from "svelte";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App.svelte";
import RegionPicker from "./lib/RegionPicker.svelte";
import { api, inTauri } from "./lib/api";
import { setLang } from "./lib/i18n.svelte";

// Linux'ta "Bölge seç" ayrı bir tam ekran pencerede açılır; o pencere yalnızca seçiciyi gösterir.
const page = inTauri && getCurrentWindow().label === "region" ? RegionPicker : App;

// Önce dil öğrenilir ki pencere bir an bile yanlış dilde görünmesin.
api
  .uiLanguage()
  .then(setLang, () => {})
  .then(() => mount(page, { target: document.getElementById("app")! }));