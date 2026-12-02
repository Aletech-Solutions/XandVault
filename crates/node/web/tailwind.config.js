/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        vault: {
          bg: "#0b0e14",
          panel: "#131823",
          panel2: "#1a2130",
          border: "#242c3d",
          accent: "#5b8cff",
          accent2: "#7c5bff",
          text: "#e6ebf5",
          muted: "#8a94a6",
        },
      },
    },
  },
  plugins: [],
};
