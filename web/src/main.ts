import { createApp } from "vue";
import { createRouter, createWebHistory } from "vue-router";
import App from "./App.vue";
import { routes } from "./routes";
import "./style.css";

createApp(App)
  .use(createRouter({ history: createWebHistory(), routes }))
  .mount("#app");

// The fixture switch exists only under `bun run dev`; the build drops it.
if (import.meta.env.DEV)
  void import("./DevData.vue").then(({ default: DevData }) => {
    createApp(DevData).mount(
      document.body.appendChild(document.createElement("div")),
    );
  });
