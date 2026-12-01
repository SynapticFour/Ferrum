# Ferrum UI: build React app and serve with nginx
# Tag: node:26-alpine
# Static output is architecture-neutral: build it once on the build host's platform.
FROM --platform=$BUILDPLATFORM node:26-alpine@sha256:6bd9ab43c0ec0190ca7b2d193906cb8b7edf6e7f4afa43ddeccd6452710bffb5 AS builder
WORKDIR /app
ARG VITE_ENABLE_PROBLEM_REPORT=true
ARG VITE_PROBLEM_REPORT_EMAIL=contact@synapticfour.com
ARG VITE_PROBLEM_REPORT_GITHUB_REPO=SynapticFour/Ferrum
ENV VITE_ENABLE_PROBLEM_REPORT=$VITE_ENABLE_PROBLEM_REPORT
ENV VITE_PROBLEM_REPORT_EMAIL=$VITE_PROBLEM_REPORT_EMAIL
ENV VITE_PROBLEM_REPORT_GITHUB_REPO=$VITE_PROBLEM_REPORT_GITHUB_REPO
COPY package.json package-lock.json* ./
RUN npm ci 2>/dev/null || npm install
COPY . .
RUN npm run build

# Tag: nginx:alpine
FROM nginx:alpine@sha256:7fc0fb4af7bf006aeb31aea88069976060f8f0a0a86b667126742cc17f4e31ae
COPY --from=builder /app/dist /usr/share/nginx/html
RUN echo 'server { listen 80; root /usr/share/nginx/html; index index.html; location / { try_files $uri $uri/ /index.html; } }' > /etc/nginx/conf.d/default.conf
EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]
