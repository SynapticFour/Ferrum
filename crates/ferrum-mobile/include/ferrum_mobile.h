/* SPDX-License-Identifier: Apache-2.0
 * Ferrum Edge embedded in an app (experimental, ADR-039).
 * Swift: add this header to the bridging header and link the XCFramework. */
#ifndef FERRUM_MOBILE_H
#define FERRUM_MOBILE_H

#include <stdint.h>

#define FERRUM_OK              0
#define FERRUM_ERR_RUNNING     1
#define FERRUM_ERR_ARG         2
#define FERRUM_ERR_RUNTIME     3
#define FERRUM_ERR_NOT_RUNNING 4
#define FERRUM_ERR_TIMEOUT     5

#ifdef __cplusplus
extern "C" {
#endif

/* Start the gateway with a Ferrum TOML config (NUL-terminated UTF-8 path). */
int32_t ferrum_mobile_start(const char *config_path);
/* Drain and stop; waits up to 30 s. */
int32_t ferrum_mobile_stop(void);
/* 1 while running, else 0. */
int32_t ferrum_mobile_is_running(void);

#ifdef __cplusplus
}
#endif

#endif /* FERRUM_MOBILE_H */
