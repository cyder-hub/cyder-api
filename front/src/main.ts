import { createApp } from "vue";
import App from "./App.vue";
import router from "./router";
import pinia from "./store";
import i18n from "./i18n";
import { startAuthCoordination } from "./services/auth";
import { startAccountCacheIsolation } from "./store/accountCache";
import "./style.css";

const app = createApp(App);

app.use(pinia);
startAccountCacheIsolation(pinia);
startAuthCoordination();
app.use(router);
app.use(i18n);

app.mount("#app");
