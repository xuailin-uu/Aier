import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { CalendarDays } from "lucide-react";

const icon = renderToStaticMarkup(createElement(CalendarDays, { "aria-label": "预约日历" }));
document.querySelector("#reservation")!.innerHTML = "<h1>预约</h1>" + icon;
