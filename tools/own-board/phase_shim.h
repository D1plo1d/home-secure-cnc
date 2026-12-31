// SPDX-License-Identifier: GPL-3.0-only
//
// What src/stm32/phase_exec.c of github.com/hyiger/coreone-indx-klipper wants of an STM32F427, for a board that is not there
// (board.c): a timer, and what sends five bytes to a driver by itself. `build.sh` puts this in place of its own headers.
#ifndef PHASE_SHIM_H
#define PHASE_SHIM_H

#include <stdint.h>
#include "autoconf.h"
#include "board/gpio.h"

typedef struct { volatile uint32_t CR1, CR2, SR, DR; } SPI_TypeDef;
typedef struct { volatile uint32_t CR1, DIER, SR, EGR, PSC, ARR; } TIM_TypeDef;
typedef struct { volatile uint32_t CR, NDTR, PAR, M0AR, FCR; } DMA_Stream_TypeDef;
typedef struct { volatile uint32_t HISR, HIFCR; } DMA_TypeDef;
typedef struct { volatile uint32_t AHB1ENR, APB2ENR; } RCC_TypeDef;
extern SPI_TypeDef shim_spi3;
extern TIM_TypeDef shim_tim8;
extern DMA_Stream_TypeDef shim_stream5;
extern DMA_TypeDef shim_dma1;
extern RCC_TypeDef shim_rcc;
#define TIM8 (&shim_tim8)
#define SPI3 (&shim_spi3)
#define DMA1 (&shim_dma1)
#define DMA1_Stream5 (&shim_stream5)
#define RCC (&shim_rcc)

// Any numbers do, as nothing else reads them.
enum {
    SPI_CR1_SPE = 1 << 6, SPI_CR1_BR_Pos = 3, SPI_CR1_BR_Msk = 7 << 3, SPI_CR2_TXDMAEN = 1 << 1, SPI_SR_BSY = 1 << 7,
    TIM_CR1_CEN = 1, TIM_DIER_UIE = 1, TIM_EGR_UG = 1, TIM_SR_UIF = 1,
    DMA_SxCR_EN = 1, DMA_SxCR_TCIE = 1 << 4, DMA_SxCR_DIR_0 = 1 << 6, DMA_SxCR_MINC = 1 << 10, DMA_SxCR_PL_0 = 1 << 16,
    DMA_HISR_TCIF5 = 1 << 11, DMA_HIFCR_CTCIF5 = 1 << 11, DMA_HIFCR_CHTIF5 = 1 << 10, DMA_HIFCR_CTEIF5 = 1 << 9,
    DMA_HIFCR_CDMEIF5 = 1 << 8, DMA_HIFCR_CFEIF5 = 1 << 6,
    RCC_AHB1ENR_DMA1EN = 1 << 21, RCC_APB2ENR_TIM8EN = 1 << 1,
    TIM8_UP_TIM13_IRQn = 44, DMA1_Stream5_IRQn = 16,
};
#define GPIO_FUNCTION(fn) (fn)
#define GPIO_HIGH_SPEED 0x100
static inline void gpio_peripheral(uint32_t pin, uint32_t mode, int pull) { }
#define armcm_enable_irq(FUNC, NUM, PRIORITY) do { (void)(FUNC); } while (0)
#define NVIC_DisableIRQ(num) do { } while (0)
#define NVIC_ClearPendingIRQ(num) do { } while (0)

void TIM8_UP_TIM13_IRQHandler(void);
void DMA1_Stream5_IRQHandler(void);

#endif
