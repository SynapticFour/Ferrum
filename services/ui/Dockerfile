# Ferrum UI: build React app and serve with nginx
# Tag: node:26-alpine
# Static output is architecture-neutral: build it once on the build host's platform.
FROM --platform=$BUILDPLATFORM node:26-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS builder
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
FROM nginx:alpine@sha256:25a0ee122bb000ec1286aa01f6dd34c8e01fb1a2c730e723398c513093cdc2c8
COPY --from=builder /app/dist /usr/share/nginx/html
RUN echo 'server { listen 80; root /usr/share/nginx/html; index index.html; location / { try_files $uri $uri/ /index.html; } }' > /etc/nginx/conf.d/default.conf
EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]
